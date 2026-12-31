//! Remove the channel's exact local launch from a profile-declared JSONC user configuration.

use std::{ops::Range, path::PathBuf};

use jsonc_parser::{
    ParseOptions,
    cst::{CstNode, CstObject, CstObjectProp, CstRootNode},
};

use super::{NAME, Removal, current_launch_argv};
use crate::{
    agents::manifest::McpRemoveConfig,
    hooks::{
        SettingsPrior, commit_locked_settings_with, lock_settings, open_settings_parent,
        read_settings_with_identity_at, verify_settings,
    },
    proto::ErrorBody,
    runtime::err,
};

const MAX_CONFIG: u64 = 1 << 20;

pub(super) fn run(config: &McpRemoveConfig, preview: bool) -> Result<Removal, ErrorBody> {
    let root = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|root| !root.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .filter(|root| root.is_absolute())
        .ok_or_else(|| {
            err(
                "invalid_config_path",
                "no absolute user config directory is configured",
            )
        })?;
    let directory: PathBuf = config
        .directory
        .iter()
        .fold(root, |dir, part| dir.join(part));
    let files: Vec<PathBuf> = config
        .files
        .iter()
        .map(|name| directory.join(name))
        .collect();
    if preview {
        let paths = files
            .iter()
            .map(|file| file.display().to_string())
            .collect::<Vec<_>>()
            .join(" or ");
        return Ok(Removal::ConfigPreview(format!(
            "remove the owned {NAME} entry under {} in {paths}",
            config.servers.join("."),
        )));
    }
    remove(&files, &config.servers, &current_launch_argv(&[]))
}

fn remove(
    files: &[PathBuf],
    servers: &[String],
    launches: &[Vec<String>],
) -> Result<Removal, ErrorBody> {
    let Some(first) = files.first() else {
        return Err(err("invalid_params", "missing MCP configuration filename"));
    };
    let Some(dir) = open_settings_parent(first, false)? else {
        return Ok(Removal::NotRegistered);
    };
    let _lock = lock_settings(&dir)?;
    let mut sources = Vec::with_capacity(files.len());
    let mut found = None;
    for file in files {
        let name = file
            .file_name()
            .ok_or_else(|| err("invalid_params", "missing MCP configuration filename"))?;
        let snapshot = read_settings_with_identity_at(&dir, name.as_ref(), MAX_CONFIG)?;
        if let Some(snapshot) = &snapshot
            && let Some((document, entry)) = find_entry(&snapshot.text, servers)?
        {
            if found.is_some() {
                return Err(err(
                    "refused",
                    "MCP registration occurs in more than one user configuration",
                ));
            }
            found = Some((file, document, entry));
        }
        sources.push((file, snapshot));
    }
    let Some((file, document, entry)) = found else {
        return Ok(Removal::NotRegistered);
    };
    if !entry
        .object_value()
        .is_some_and(|entry| owns(&entry, launches))
    {
        return Err(err(
            "refused",
            "MCP registration does not match this install's local command",
        ));
    }
    let snapshot = sources
        .iter()
        .find(|(path, _)| *path == file)
        .and_then(|(_, snapshot)| snapshot.as_ref())
        .ok_or_else(|| err("conflict", "MCP configuration disappeared during removal"))?;
    let proposed = remove_entry_text(&snapshot.text, &document, entry)?;
    let prior = SettingsPrior {
        snapshot: Some((&snapshot.text, snapshot.mode)),
        identity: Some(snapshot.identity),
    };
    commit_locked_settings_with(
        &dir,
        file,
        prior,
        &proposed,
        MAX_CONFIG,
        ".before-seyal",
        |_| {
            for (path, expected) in &sources {
                if *path != file {
                    verify_settings(
                        &dir,
                        path,
                        expected.as_ref().map(|s| s.text.as_str()),
                        expected.as_ref().map(|s| s.identity),
                        MAX_CONFIG,
                    )?;
                }
            }
            Ok(None)
        },
    )?;
    Ok(Removal::Removed)
}

fn remove_entry_text(
    text: &str,
    document: &CstRootNode,
    entry: CstObjectProp,
) -> Result<String, ErrorBody> {
    if document.to_string() != text {
        return Err(err(
            "refused",
            "MCP configuration cannot be edited without changing unrelated text",
        ));
    }
    // Remove exactly the property and one separator. The CST's general-purpose removal
    // also trims nearby trivia, including comments that can belong to neighboring entries.
    let comma = entry
        .trailing_comma()
        .map(CstNode::from)
        .or_else(|| entry.previous_siblings().find(CstNode::is_comma));
    let mut removals = vec![node_range(entry.into())];
    removals.extend(comma.map(node_range));
    removals.sort_by_key(|range| std::cmp::Reverse(range.start));
    let mut proposed = text.to_owned();
    for range in removals {
        proposed.replace_range(range, "");
    }
    Ok(proposed)
}

fn node_range(mut node: CstNode) -> Range<usize> {
    let length = node.to_string().len();
    let mut start = 0;
    while let Some(parent) = node.parent() {
        start += parent
            .children()
            .iter()
            .take(node.child_index())
            .map(|sibling| sibling.to_string().len())
            .sum::<usize>();
        node = parent.into();
    }
    start..start + length
}

fn find_entry(
    text: &str,
    keys: &[String],
) -> Result<Option<(CstRootNode, CstObjectProp)>, ErrorBody> {
    let document = CstRootNode::parse(
        text,
        &ParseOptions {
            allow_comments: true,
            allow_trailing_commas: true,
            allow_loose_object_property_names: false,
            allow_missing_commas: false,
            allow_single_quoted_strings: false,
            allow_hexadecimal_numbers: false,
            allow_unary_plus_numbers: false,
            allow_bare_decimal_point_numbers: false,
            allow_non_finite_numbers: false,
            allow_extended_string_escapes: false,
        },
    )
    .map_err(|_| err("refused", "MCP configuration is not valid JSON or JSONC"))?;
    let invalid = || err("refused", "MCP configuration path is not an object");
    let mut object = document.object_value().ok_or_else(invalid)?;
    for key in keys {
        let Some(property) = unique_property(&object, key)? else {
            return Ok(None);
        };
        object = property.object_value().ok_or_else(invalid)?;
    }
    Ok(unique_property(&object, NAME)?.map(|entry| (document, entry)))
}

fn unique_property(object: &CstObject, name: &str) -> Result<Option<CstObjectProp>, ErrorBody> {
    let mut matches = object
        .properties()
        .into_iter()
        .filter(|p| p.decoded_name().as_deref() == Some(name));
    let property = matches.next();
    if matches.next().is_some() {
        return Err(err("refused", "duplicate key in MCP configuration path"));
    }
    Ok(property)
}

fn owns(object: &CstObject, launches: &[Vec<String>]) -> bool {
    // Extra fields indicate a changed registration. Do not discard the person's settings.
    if object.properties().len() != 2 {
        return false;
    }
    let local = object
        .get("type")
        .and_then(|property| property.value()?.as_string_lit()?.decoded_value().ok());
    let command = object.array_value("command").and_then(|command| {
        command
            .elements()
            .iter()
            .map(|argument| argument.as_string_lit()?.decoded_value().ok())
            .collect::<Option<Vec<_>>>()
    });
    local.as_deref() == Some("local") && command.is_some_and(|command| launches.contains(&command))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_removal_preserves_jsonc_and_only_removes_the_exact_owned_launch() {
        let dir = crate::test_support::unique_dir("owned-mcp-config");
        std::fs::create_dir_all(&dir).unwrap();
        let files = [dir.join("config.json"), dir.join("config.jsonc")];
        let table = vec!["mcp".into(), "servers".into()];
        let launches = vec![vec![
            "/Applications/Seyal Dev/seyal-term".into(),
            "--mcp".into(),
        ]];
        let owned = serde_json::json!({"type":"local", "command":launches[0]});
        let text = |entry: &serde_json::Value| {
            format!(
                "{{\n  // Keep the profile comment.\n  \"mcp\": {{ \"servers\": {{\n    \"first\": {{}}, /* first entry comment */ \"{NAME}\": {entry}, /* right comment */\n    // Keep the sibling comment.\n    \"sibling\": {{ \"type\": \"remote\" }},\n  }} }},\n}}\n"
            )
        };
        for entry in [
            serde_json::json!({"type":"local", "command":[]}),
            serde_json::json!({"type":"local", "command":["/another/seyal-mcp"]}),
            serde_json::json!({"type":"remote", "command":launches[0]}),
            serde_json::json!({"type":"local", "command":launches[0], "environment":{}}),
            serde_json::json!({"type":"local", "command":["/Applications/Seyal Dev/seyal-term", "--mcp", "--other"]}),
        ] {
            let before = text(&entry);
            std::fs::write(&files[1], &before).unwrap();
            assert_eq!(
                remove(&files, &table, &launches).unwrap_err().code,
                "refused"
            );
            assert_eq!(std::fs::read_to_string(&files[1]).unwrap(), before);
        }
        let before = text(&owned);
        std::fs::write(&files[0], &before).unwrap();
        std::fs::write(&files[1], &before).unwrap();
        assert_eq!(
            remove(&files, &table, &launches).unwrap_err().code,
            "refused"
        );
        assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), before);
        assert_eq!(std::fs::read_to_string(&files[1]).unwrap(), before);
        std::fs::remove_file(&files[0]).unwrap();
        assert_eq!(remove(&files, &table, &launches).unwrap(), Removal::Removed);
        let after = std::fs::read_to_string(&files[1]).unwrap();
        assert!(!after.contains(&format!("\"{NAME}\":")));
        assert!(after.contains("// Keep the profile comment."));
        assert!(after.contains("// Keep the sibling comment."));
        assert!(after.contains("\"first\": {}, /* first entry comment */  /* right comment */"));
        assert!(after.contains("\"sibling\": { \"type\": \"remote\" },"));
        assert_eq!(
            std::fs::read_to_string(dir.join("config.jsonc.before-seyal")).unwrap(),
            before
        );
        assert_eq!(
            remove(&files, &table, &launches).unwrap(),
            Removal::NotRegistered
        );
        std::os::unix::fs::symlink(&files[1], &files[0]).unwrap();
        assert_eq!(
            remove(&files, &table, &launches).unwrap_err().code,
            "refused"
        );
        assert_eq!(std::fs::read_to_string(&files[1]).unwrap(), after);
    }
}
