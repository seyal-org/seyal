//! A pane's identity: what it is called, where it works, what runs in it and whether that is this
//! machine. Every field says where it came from, and what cannot be established stays `unknown`
//! (never a guess). Pure: the caller does the reads.

use std::collections::HashSet;

use serde_json::{Value, json};

/// What the caller learned about one pane.
pub(super) struct Facts<'a> {
    /// The pane's name and where it came from (`manual`, `template`, `none`).
    pub name: &'a str,
    pub name_source: &'a str,
    /// The directory, and whether the process table verified it (else the shell reported it).
    pub cwd: Option<&'a str>,
    pub cwd_verified: bool,
    /// The ssh destination of a pane opened with `remote.session`.
    pub remote_host: Option<&'a str>,
    /// The process table (or the foreground group) was read for this pane.
    pub inspected: bool,
    /// The shell itself holds the terminal.
    pub at_prompt: bool,
    /// The foreground program's name, when one was found.
    pub program: Option<&'a str>,
    /// The pane's process has exited: what is shown is the last known.
    pub exited: bool,
}

/// The program's name without a path, lower case.
fn base(program: &str) -> String {
    program
        .rsplit('/')
        .next()
        .unwrap_or(program)
        .to_ascii_lowercase()
}

/// `ui.remote_programs`: comma-separated or JSON array, lower case.
pub(super) fn parse_programs(raw: &str) -> HashSet<String> {
    let list: Vec<String> =
        serde_json::from_str(raw).unwrap_or_else(|_| raw.split(',').map(str::to_owned).collect());
    list.into_iter()
        .map(|s| base(s.trim()))
        .filter(|s| !s.is_empty())
        .collect()
}

/// The identity row. `connection` is `local`, `remote` or `unknown`; `confidence` (`high`,
/// `medium`, `low`, `none`) says how far `connection` can be trusted, and `connection_basis` why.
pub(super) fn identity(f: &Facts, remote_programs: &HashSet<String>) -> Value {
    let (connection, basis, confidence, program, program_source) = if let Some(host) = f.remote_host
    {
        // The destination is known; nothing runs on this machine to inspect.
        let _ = host;
        ("remote", Some("session_host"), "high", None, None)
    } else if f.exited {
        ("local", Some("session"), "high", None, None)
    } else if !f.inspected {
        // The shell may be running anything: without a read, say so.
        ("unknown", None, "none", None, None)
    } else if f.at_prompt {
        ("local", Some("shell_prompt"), "high", None, None)
    } else if let Some(p) = f.program {
        let source = Some("process_table");
        if remote_programs.contains(&base(p)) {
            ("remote", Some("program_name"), "medium", Some(p), source)
        } else {
            // A program outside the list may still be a launcher into another machine.
            ("local", Some("process_table"), "medium", Some(p), source)
        }
    } else {
        ("unknown", None, "none", None, None)
    };
    json!({
        "name": f.name, "name_source": f.name_source,
        "cwd": f.cwd,
        "cwd_source": f.cwd.map(|_| if f.cwd_verified { "process" } else { "shell_report" }),
        "program": program, "program_source": program_source,
        "connection": connection, "connection_basis": basis, "confidence": confidence,
        "host": f.remote_host,
        "stale": f.exited,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> HashSet<String> {
        parse_programs("ssh,mosh,et,telnet,kubectl")
    }

    fn facts<'a>() -> Facts<'a> {
        Facts {
            name: "pane",
            name_source: "template",
            cwd: Some("/work"),
            cwd_verified: true,
            remote_host: None,
            inspected: true,
            at_prompt: false,
            program: None,
            exited: false,
        }
    }

    #[test]
    fn list_parses_commas_json_paths_and_case() {
        assert_eq!(
            parse_programs(" SSH, /usr/bin/Mosh ,,"),
            HashSet::from(["ssh".to_owned(), "mosh".to_owned()])
        );
        assert_eq!(
            parse_programs(r#"["kubectl","oc"]"#),
            HashSet::from(["kubectl".to_owned(), "oc".to_owned()])
        );
    }

    #[test]
    fn a_shell_at_its_prompt_is_local_without_a_program() {
        let id = identity(
            &Facts {
                at_prompt: true,
                program: Some("zsh"),
                ..facts()
            },
            &defaults(),
        );
        assert_eq!(id["connection"], "local");
        assert_eq!(id["confidence"], "high");
        assert!(id["program"].is_null());
    }

    #[test]
    fn ordinary_programs_are_local_with_medium_confidence() {
        for p in ["python3", "node", "make", "cargo", "vim"] {
            let id = identity(
                &Facts {
                    program: Some(p),
                    ..facts()
                },
                &defaults(),
            );
            assert_eq!(
                (id["connection"].as_str(), id["confidence"].as_str()),
                (Some("local"), Some("medium")),
                "{p}"
            );
            assert_eq!(id["program"], p);
            assert_eq!(id["program_source"], "process_table");
        }
    }

    #[test]
    fn a_listed_wrapper_is_remote_by_name_only() {
        for p in ["ssh", "/usr/bin/ssh", "MOSH"] {
            let id = identity(
                &Facts {
                    program: Some(p),
                    ..facts()
                },
                &defaults(),
            );
            assert_eq!(id["connection"], "remote", "{p}");
            assert_eq!(id["connection_basis"], "program_name");
            assert_eq!(id["confidence"], "medium");
        }
    }

    #[test]
    fn the_wrapper_list_is_data() {
        let id = identity(
            &Facts {
                program: Some("kubectl"),
                ..facts()
            },
            &defaults(),
        );
        assert_eq!(id["connection"], "remote", "listed by default");
        let id = identity(
            &Facts {
                program: Some("mytool"),
                ..facts()
            },
            &defaults(),
        );
        assert_eq!(id["connection"], "local", "not listed");
        let id = identity(
            &Facts {
                program: Some("mytool"),
                ..facts()
            },
            &parse_programs("ssh,mytool"),
        );
        assert_eq!(id["connection"], "remote");
        let id = identity(
            &Facts {
                program: Some("ssh"),
                ..facts()
            },
            &parse_programs(""),
        );
        assert_eq!(id["connection"], "local", "an empty list lists nothing");
    }

    #[test]
    fn nothing_read_stays_unknown() {
        let id = identity(
            &Facts {
                inspected: false,
                ..facts()
            },
            &defaults(),
        );
        assert_eq!(
            (id["connection"].as_str(), id["confidence"].as_str()),
            (Some("unknown"), Some("none"))
        );
        assert!(id["program"].is_null() && id["connection_basis"].is_null());
        // Read, but no program could be named away from the prompt.
        let id = identity(&facts(), &defaults());
        assert_eq!(id["connection"], "unknown");
    }

    #[test]
    fn a_remote_session_is_remote_and_its_program_is_not_claimed() {
        let id = identity(
            &Facts {
                remote_host: Some("dev"),
                cwd_verified: false,
                program: Some("zsh"),
                ..facts()
            },
            &defaults(),
        );
        assert_eq!(id["connection"], "remote");
        assert_eq!(id["connection_basis"], "session_host");
        assert_eq!(id["host"], "dev");
        assert!(id["program"].is_null());
        assert_eq!(id["cwd_source"], "shell_report");
    }

    #[test]
    fn an_exited_pane_is_stale_and_names_no_program() {
        let id = identity(
            &Facts {
                exited: true,
                program: Some("make"),
                ..facts()
            },
            &defaults(),
        );
        assert_eq!(id["stale"], true);
        assert!(id["program"].is_null());
        assert_eq!(id["connection"], "local");
    }

    #[test]
    fn cwd_says_who_vouches_for_it() {
        let id = identity(
            &Facts {
                cwd_verified: false,
                ..facts()
            },
            &defaults(),
        );
        assert_eq!(id["cwd_source"], "shell_report");
        let id = identity(
            &Facts {
                cwd: None,
                ..facts()
            },
            &defaults(),
        );
        assert!(id["cwd"].is_null() && id["cwd_source"].is_null());
    }
}
