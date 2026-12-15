//! Shell completion for `seyalctl` (SCRIPT-001), generated from the action registry so it cannot
//! drift: the first word completes to a subcommand or action name, `help` completes to an action
//! name, and `--json` is offered everywhere.

use crate::runtime::ActionSpec;

/// Subcommands handled by the CLI itself, besides actions.
pub const SUBCOMMANDS: &[&str] = &[
    "help",
    "events",
    "skill",
    "setup",
    "run",
    "completion",
    "compat-pane",
    "compat-mux",
    "version",
];

pub const SHELLS: &[&str] = &["bash", "zsh", "fish"];

fn words(specs: &[ActionSpec]) -> Vec<&'static str> {
    let mut w: Vec<&'static str> = specs.iter().map(|a| a.name).collect();
    w.extend(SUBCOMMANDS);
    w.sort_unstable();
    w.dedup();
    w
}

/// The completion script for `shell`, or an error naming the supported shells. Action names are
/// registry identifiers; any containing a character outside `[a-z0-9._-]` is refused so the script
/// can never carry shell syntax.
pub fn script(shell: &str, specs: &[ActionSpec]) -> Result<String, String> {
    let w = words(specs);
    if let Some(bad) = w.iter().find(|n| {
        !n.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    }) {
        return Err(format!("action name {bad:?} is not completion-safe"));
    }
    let all = w.join(" ");
    let actions = specs.iter().map(|a| a.name).collect::<Vec<_>>().join(" ");
    match shell {
        "bash" => Ok(format!(
            r#"# bash completion for seyalctl (generated; `seyalctl completion bash`)
_seyalctl() {{
    local cur prev words_all actions
    cur="${{COMP_WORDS[COMP_CWORD]}}"
    prev="${{COMP_WORDS[COMP_CWORD-1]}}"
    words_all="{all}"
    actions="{actions}"
    if [ "$COMP_CWORD" -eq 1 ]; then
        COMPREPLY=( $(compgen -W "$words_all --json --version --help" -- "$cur") )
    elif [ "$prev" = help ]; then
        COMPREPLY=( $(compgen -W "$actions --json" -- "$cur") )
    elif [ "$prev" = completion ]; then
        COMPREPLY=( $(compgen -W "bash zsh fish" -- "$cur") )
    else
        COMPREPLY=( $(compgen -W "--json" -- "$cur") )
    fi
}}
complete -F _seyalctl seyalctl
"#
        )),
        "zsh" => Ok(format!(
            r#"#compdef seyalctl
# zsh completion for seyalctl (generated; `seyalctl completion zsh`)
_seyalctl() {{
    local -a words_all actions
    words_all=({all})
    actions=({actions})
    if (( CURRENT == 2 )); then
        _describe 'action' words_all
    elif [[ $words[2] == help ]]; then
        _describe 'action' actions
    elif [[ $words[2] == completion ]]; then
        _values 'shell' bash zsh fish
    else
        _values 'option' --json
    fi
}}
compdef _seyalctl seyalctl
"#
        )),
        "fish" => {
            let mut s = String::from(
                "# fish completion for seyalctl (generated; `seyalctl completion fish`)\ncomplete -c seyalctl -f\n",
            );
            s.push_str("complete -c seyalctl -l json -d 'machine-readable output'\n");
            s.push_str("complete -c seyalctl -l version -d 'print the version'\n");
            for n in &w {
                let desc = specs
                    .iter()
                    .find(|a| a.name == *n)
                    .map(|a| a.description.replace('\'', "").replace('\n', " "))
                    .unwrap_or_else(|| "subcommand".into());
                s.push_str(&format!(
                    "complete -c seyalctl -n '__fish_use_subcommand' -a {n} -d '{desc}'\n"
                ));
            }
            s.push_str(&format!(
                "complete -c seyalctl -n '__fish_seen_subcommand_from help' -a '{actions}'\n"
            ));
            s.push_str(
                "complete -c seyalctl -n '__fish_seen_subcommand_from completion' -a 'bash zsh fish'\n",
            );
            Ok(s)
        }
        other => Err(format!(
            "unknown shell {other:?}; use one of: bash, zsh, fish"
        )),
    }
}
