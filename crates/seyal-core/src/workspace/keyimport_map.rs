//! What a command of a tmux file does in Seyal (I10.3), and which keys a terminal program
//! already uses (I10.4). The rule: a key is "Works" only if EVERY word of its command was
//! understood. Each command has one list of the flags it knows and which of them take a value;
//! a flag, a bundle of flags, a target, a number or a missing value that is not understood leaves
//! the key out with a reason. Nothing falls through to a default.

use serde_json::{Value, json};

pub(crate) enum Mapped {
    Action {
        did: String,
        action: String,
        params: Value,
    },
    Left {
        did: String,
        reason: String,
    },
}

fn act(did: &str, action: &str, params: Value) -> Mapped {
    Mapped::Action {
        did: did.into(),
        action: action.into(),
        params,
    }
}

fn left(did: &str, reason: &str) -> Mapped {
    Mapped::Left {
        did: did.into(),
        reason: reason.into(),
    }
}

/// The words of a command after its name: the flags given (a letter each), the values of the
/// flags that take one, and the words that are not flags.
struct Words {
    on: Vec<char>,
    values: Vec<(char, String)>,
    rest: Vec<String>,
}

impl Words {
    fn has(&self, f: char) -> bool {
        self.on.contains(&f)
    }
    fn value(&self, f: char) -> Option<&str> {
        self.values
            .iter()
            .find(|(c, _)| *c == f)
            .map(|(_, v)| v.as_str())
    }
}

/// Reads `args` with the flags a command knows: `bools` take no value, `vals` take one (the rest
/// of the word, or the next word). A bundle (`-ht`, `-Zt 2`) goes through the same list. Any
/// other flag is an error, and so is a flag that lacks its value.
fn read(args: &[String], bools: &str, vals: &str) -> Result<Words, Box<str>> {
    let mut w = Words {
        on: vec![],
        values: vec![],
        rest: vec![],
    };
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        i += 1;
        if a == "--" {
            w.rest.extend(args[i..].iter().cloned());
            break;
        }
        if a.len() < 2 || !a.starts_with('-') {
            w.rest.push(a.clone());
            w.rest.extend(args[i..].iter().cloned());
            break;
        }
        let letters: Vec<char> = a.chars().skip(1).collect();
        let mut k = 0;
        while k < letters.len() {
            let c = letters[k];
            k += 1;
            if bools.contains(c) {
                w.on.push(c);
            } else if vals.contains(c) {
                let attached: String = letters[k..].iter().collect();
                let value = if attached.is_empty() {
                    let v = args
                        .get(i)
                        .cloned()
                        .ok_or_else(|| Box::<str>::from(format!("the flag -{c} has no value")))?;
                    i += 1;
                    v
                } else {
                    attached
                };
                if w.values.iter().any(|(seen, _)| *seen == c) {
                    return Err(format!("the flag -{c} is given twice").into());
                }
                w.values.push((c, value));
                break;
            } else {
                return Err(format!("the flag -{c} is not one Seyal understands").into());
            }
        }
    }
    Ok(w)
}

/// `-c "#{pane_current_path}"` (the same folder) is what Seyal does anyway; any other folder is
/// not something a key can give.
fn folder_ok(w: &Words) -> Result<(), Box<str>> {
    match w.value('c') {
        None | Some("#{pane_current_path}") => Ok(()),
        Some(_) => Err("starts in a fixed folder, which Seyal does not choose from a key".into()),
    }
}

/// Shorthand: read the flags, or leave the key out with why.
fn with(
    did: &str,
    args: &[String],
    bools: &str,
    vals: &str,
    then: impl FnOnce(Words) -> Mapped,
) -> Mapped {
    match read(args, bools, vals) {
        Ok(w) => then(w),
        Err(why) => left(did, &why),
    }
}

/// `then`, when the command has no word beyond the flags it knows.
fn plain(
    did: &str,
    args: &[String],
    bools: &str,
    vals: &str,
    then: impl FnOnce(Words) -> Mapped,
) -> Mapped {
    with(did, args, bools, vals, |w| {
        if w.rest.is_empty() {
            then(w)
        } else {
            left(did, "has words Seyal does not understand")
        }
    })
}

fn pane_cycle(direction: &str) -> Value {
    serde_json::from_str(if direction == "next" {
        crate::userconfig::PANE_NEXT
    } else {
        crate::userconfig::PANE_PREVIOUS
    })
    .unwrap_or(Value::Null)
}

/// The command `words[0]` with its arguments. `base_index` is the number the file gives the
/// first window.
pub(crate) fn map_command(words: &[String], base_index: i64) -> Mapped {
    let name = words[0].as_str();
    let args = &words[1..];
    match name {
        "new-window" | "neww" => plain("New window", args, "", "c", |w| match folder_ok(&w) {
            Ok(()) => act("New window", "tab.create", json!({})),
            Err(why) => left("New window", &why),
        }),
        "split-window" | "splitw" => {
            let did = |w: &Words| {
                if w.has('h') {
                    "Split left and right"
                } else {
                    "Split top and bottom"
                }
            };
            plain("Split the pane", args, "hv", "c", |w| {
                if w.has('h') && w.has('v') {
                    return left("Split the pane", "asks for both directions");
                }
                let d = did(&w);
                match folder_ok(&w) {
                    Ok(()) => act(
                        d,
                        "pane.split",
                        json!({"dir": if w.has('h') {"right"} else {"down"}}),
                    ),
                    Err(why) => left(d, &why),
                }
            })
        }
        "kill-pane" | "killp" => plain("Close the pane", args, "", "", |_| {
            act("Close the pane", "pane.close", json!({}))
        }),
        "kill-window" | "killw" => plain("Close the window", args, "", "", |_| {
            act("Close the window", "tab.close", json!({}))
        }),
        "next-window" | "next" => plain("Next window", args, "", "", |_| {
            act("Next window", "tab.navigate", json!({"direction": "next"}))
        }),
        "previous-window" | "prev" => plain("Previous window", args, "", "", |_| {
            act(
                "Previous window",
                "tab.navigate",
                json!({"direction": "previous"}),
            )
        }),
        "last-window" | "last" => plain("Back to the last window", args, "", "", |_| {
            act(
                "Back to the last window",
                "tab.history",
                json!({"direction": "back"}),
            )
        }),
        "select-window" | "selectw" => select_window(args, base_index),
        "select-pane" | "selectp" => select_pane(args),
        "last-pane" | "lastp" => plain("Last pane", args, "", "", |_| {
            act("Last pane", "pane.focus_previous", json!({}))
        }),
        "resize-pane" | "resizep" => plain("Resize the pane", args, "Z", "", |w| {
            if w.has('Z') {
                act("Zoom the pane", "pane.zoom_toggle", json!({}))
            } else {
                left(
                    "Resize the pane",
                    "Seyal has no key that resizes by a set step",
                )
            }
        }),
        "break-pane" | "breakp" => plain("Move the pane to its own window", args, "", "", |_| {
            act(
                "Move the pane to its own window",
                "pane.break_out",
                json!({}),
            )
        }),
        "copy-mode" => plain("Copy mode", args, "", "", |_| {
            act("Copy mode", "copymode.enter", json!({}))
        }),
        "rename-window" | "renamew" => plain("Rename the window", args, "", "", |_| {
            act("Rename the window", "tab.rename", json!({}))
        }),
        "next-layout" | "nextl" => plain("Next layout", args, "", "", |_| {
            act(
                "Next layout",
                "layout.template.cycle",
                json!({"direction": "next"}),
            )
        }),
        "previous-layout" | "prevl" => plain("Previous layout", args, "", "", |_| {
            act(
                "Previous layout",
                "layout.template.cycle",
                json!({"direction": "previous"}),
            )
        }),
        "select-layout" | "selectl" => with("Change the layout", args, "", "", |w| {
            match w.rest.as_slice() {
                [l] if matches!(l.as_str(), "even-horizontal" | "even-vertical" | "tiled") => {
                    act("Even out the panes", "pane.balance", json!({}))
                }
                _ => left(
                    "Change the layout",
                    "a layout Seyal does not have under that name",
                ),
            }
        }),
        "detach-client" | "detach" => plain("Detach", args, "", "", |_| {
            act("Detach", "window.close", json!({}))
        }),
        "send-prefix" => left(
            "Send the prefix to the program",
            "built in: press the prefix twice",
        ),
        "run-shell" | "run" | "if-shell" | "if" | "pipe-pane" => {
            left("Runs a command", "Seyal does not run it")
        }
        "source-file" | "source" => left("Loads another file", "Seyal does not follow other files"),
        "send-keys" | "send" => left("Types keys", "Seyal does not type for a key"),
        "command-prompt" => left("Asks for a command", "Seyal does not open a command prompt"),
        other => Mapped::Left {
            did: format!("Runs {other}"),
            reason: "Seyal has no key action for it".into(),
        },
    }
}

fn select_pane(args: &[String]) -> Mapped {
    const DID: &str = "Pick a pane";
    with(DID, args, "LRUDl", "t", |w| {
        if !w.rest.is_empty() {
            return left(DID, "has words Seyal does not understand");
        }
        let dirs: Vec<char> = "LRUD".chars().filter(|c| w.has(*c)).collect();
        let picks = dirs.len() + usize::from(w.has('l')) + usize::from(w.value('t').is_some());
        if picks != 1 {
            return left(DID, "asks for more or less than one pane to go to");
        }
        if let Some(c) = dirs.first() {
            let (d, did) = match c {
                'L' => ("left", "Pane to the left"),
                'R' => ("right", "Pane to the right"),
                'U' => ("up", "Pane above"),
                _ => ("down", "Pane below"),
            };
            return act(did, "pane.focus_directional", json!({"direction": d}));
        }
        if w.has('l') {
            return act("Last pane", "pane.focus_previous", json!({}));
        }
        // Only these spellings name the next and the previous pane. `:+` is the next window.
        match w.value('t') {
            Some(":.+" | ".+" | "+") => act("Next pane", "pane.cycle", pane_cycle("next")),
            Some(":.-" | ".-" | "-") => act("Previous pane", "pane.cycle", pane_cycle("previous")),
            _ => left(DID, "names a pane Seyal cannot pick by key"),
        }
    })
}

fn select_window(args: &[String], base_index: i64) -> Mapped {
    const DID: &str = "Pick a window";
    with(DID, args, "npl", "t", |w| {
        if !w.rest.is_empty() {
            return left(DID, "has words Seyal does not understand");
        }
        let picks = usize::from(w.has('n'))
            + usize::from(w.has('p'))
            + usize::from(w.has('l'))
            + usize::from(w.value('t').is_some());
        if picks != 1 {
            return left(DID, "asks for more or less than one window to go to");
        }
        if w.has('n') {
            return act("Next window", "tab.navigate", json!({"direction": "next"}));
        }
        if w.has('p') {
            return act(
                "Previous window",
                "tab.navigate",
                json!({"direction": "previous"}),
            );
        }
        if w.has('l') {
            return act(
                "Back to the last window",
                "tab.history",
                json!({"direction": "back"}),
            );
        }
        let target = w.value('t').unwrap_or("");
        // One optional `:` before the window, nothing else.
        let target = target.strip_prefix(':').unwrap_or(target);
        match target {
            // "+N" and "-N" above one are not "next" and "previous".
            "+" | "+1" => act("Next window", "tab.navigate", json!({"direction": "next"})),
            "-" | "-1" => act(
                "Previous window",
                "tab.navigate",
                json!({"direction": "previous"}),
            ),
            "^" => act("Go to the first window", "tab.select", json!({"index": 0})),
            "$" => act(
                "Go to the last window in the list",
                "tab.select",
                json!({"last": true}),
            ),
            n if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => match n.parse::<i64>() {
                Ok(v) if v >= base_index && v - base_index < 64 => act(
                    &format!("Go to window {v}"),
                    "tab.select",
                    json!({"index": v - base_index}),
                ),
                _ => left(DID, "names a window Seyal cannot pick by key"),
            },
            _ => left(DID, "names a window Seyal cannot pick by key"),
        }
    })
}

/// The default of the `keys.terminal_keys` setting: keys that programs in the terminal already
/// use (common line editing), each as `chord=what it does`, separated by `;`. A key of a file
/// that is pressed alone and is in this list is shown as "in use" and is bound only when the
/// person says so. A person adds or removes entries in the setting.
pub(crate) const DEFAULT_TERMINAL_KEYS: &str = "alt+left=Moves one word; alt+right=Moves one word; alt+b=Moves one word back; alt+f=Moves one word forward; alt+d=Deletes a word; alt+backspace=Deletes a word; ctrl+left=Moves one word; ctrl+right=Moves one word; ctrl+a=Goes to the start of the line; ctrl+b=Moves one character back; ctrl+c=Stops the program; ctrl+d=Ends the input; ctrl+e=Goes to the end of the line; ctrl+f=Moves one character forward; ctrl+k=Deletes to the end of the line; ctrl+l=Clears the screen; ctrl+n=Next in history; ctrl+p=Previous in history; ctrl+r=Searches the history; ctrl+u=Deletes to the start of the line; ctrl+w=Deletes a word; ctrl+z=Pauses the program";

/// What `chord` does for a program in the terminal, per the `keys.terminal_keys` setting.
pub(crate) fn terminal_use(setting: &str, chord: &str) -> Option<String> {
    setting.split(';').find_map(|entry| {
        let (c, note) = entry
            .split_once('=')
            .unwrap_or((entry, "Used by programs in the terminal"));
        let c = super::keys::normalize_in("global", c.trim()).ok()?;
        (c == chord).then(|| note.trim().to_string())
    })
}

/// What a key will do, in the words a person uses for it. The same words are used for a key
/// already bound ("Already runs ..."). An action without words here keeps its general title.
pub(crate) fn describe(action: &str, params: &Value) -> Option<String> {
    let dir = params["dir"]
        .as_str()
        .or_else(|| params["direction"].as_str());
    Some(
        match (action, dir) {
            ("tab.create", _) => "New tab",
            ("pane.split", Some("right")) => "Split right",
            ("pane.split", Some("down")) => "Split down",
            ("pane.close", _) => "Close the pane",
            ("tab.close", _) => "Close the tab",
            ("pane.zoom" | "pane.zoom_toggle", _) => "Make the pane large",
            ("pane.focus_directional", Some("left")) => "Pane to the left",
            ("pane.focus_directional", Some("right")) => "Pane to the right",
            ("pane.focus_directional", Some("up")) => "Pane above",
            ("pane.focus_directional", Some("down")) => "Pane below",
            ("pane.cycle", Some("previous")) => "Previous pane",
            ("pane.cycle", _) => "Next pane",
            ("pane.focus_previous", _) => "Back to the last pane",
            ("tab.navigate", Some("previous")) => "Previous tab",
            ("tab.navigate", _) => "Next tab",
            ("tab.history", _) => "Back to the last tab you were on",
            ("tab.select", _) if params["last"] == true => "Last tab in the list",
            ("tab.select", _) => {
                return params["index"].as_u64().map(|i| format!("Tab {}", i + 1));
            }
            ("pane.break_out", _) => "Move the pane to a tab of its own",
            ("window.close", _) => "Close the window, work goes on",
            ("help.keys", _) => "List the keys",
            ("layout.choose", _) => "Choose a layout",
            ("layout.template.cycle", _) => "Next saved layout",
            ("copymode.enter", _) => "Copy mode",
            ("tab.rename", _) => "Rename the tab",
            ("workspace.rename", _) => "Rename the workspace",
            ("session.search", _) => "Search the terminal",
            ("pane.balance", _) => "Even out the panes",
            ("pane.rotate_split", _) => "Rotate the split",
            _ => return None,
        }
        .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    fn mapped(s: &str) -> Mapped {
        map_command(&words(s), 0)
    }

    fn works(s: &str) -> bool {
        matches!(mapped(s), Mapped::Action { .. })
    }

    fn action_of(s: &str) -> (String, Value) {
        match mapped(s) {
            Mapped::Action { action, params, .. } => (action, params),
            Mapped::Left { reason, .. } => panic!("{s}: left out: {reason}"),
        }
    }

    /// Every command that is understood, with the words it is understood with.
    const SUPPORTED: &[&str] = &[
        "new-window",
        "new-window -c #{pane_current_path}",
        "split-window -h",
        "split-window -v",
        "split-window -h -c #{pane_current_path}",
        "kill-pane",
        "kill-window",
        "next-window",
        "previous-window",
        "last-window",
        "select-window -n",
        "select-window -p",
        "select-window -l",
        "select-window -t :3",
        "select-pane -L",
        "select-pane -R",
        "select-pane -U",
        "select-pane -D",
        "select-pane -l",
        "select-pane -t :.+",
        "last-pane",
        "resize-pane -Z",
        "break-pane",
        "copy-mode",
        "rename-window",
        "next-layout",
        "previous-layout",
        "select-layout tiled",
        "detach-client",
    ];

    #[test]
    fn every_command_is_understood_as_it_is_written() {
        for s in SUPPORTED {
            assert!(works(s), "{s}");
        }
    }

    #[test]
    fn a_word_that_is_not_understood_never_gives_a_key_that_works() {
        for s in SUPPORTED {
            let (name, rest) = s.split_once(' ').unwrap_or((s, ""));
            // An unknown flag, alone and in a bundle with one the command knows.
            for flag in ["-Q", "-QZ", "-hQ", "-Zt", "-ht", "-9"] {
                let with = |at_start: bool| {
                    if at_start {
                        format!("{name} {flag} {rest}")
                    } else {
                        format!("{name} {rest} {flag}")
                    }
                };
                for at_start in [true, false] {
                    let line = with(at_start);
                    // A flag that is known for this command (such as -Zt for resize-pane with a
                    // value) may still work only when it means what it says.
                    if works(&line) {
                        let (a, _) = action_of(&line);
                        let (base, _) = action_of(s);
                        assert_eq!(a, base, "{line} works with another meaning");
                        // A known bundle must not add a word that changes nothing visible.
                        assert!(!flag.contains('Q'), "{line}: an unknown flag works");
                    }
                }
            }
            // A word after the command that it does not take.
            if !s.starts_with("select-layout") {
                assert!(!works(&format!("{s} extra")), "{s} extra");
            }
            // A target of every form, for a command that does not read one.
            if !s.starts_with("select-window") && !s.starts_with("select-pane") {
                for target in [
                    ":1", "3", ":.2", "sess:3", "+2", "-3", "+1", "{next}", "!", "%5", "@2", "=x",
                    "",
                ] {
                    for flag in ["-t", "-s"] {
                        assert!(
                            !works(&format!("{s} {flag} {target}")),
                            "{s} {flag} {target:?} works"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_target_of_select_window_and_select_pane_is_read_exactly_or_left_out() {
        for (t, want) in [
            ("+1", Some(("tab.navigate", "next"))),
            ("+", Some(("tab.navigate", "next"))),
            ("-1", Some(("tab.navigate", "previous"))),
            ("-", Some(("tab.navigate", "previous"))),
            ("+2", None),
            ("-3", None),
            ("sess:3", None),
            (":1.2", None),
            ("{next}", None),
            ("!", None),
            ("%5", None),
            ("@2", None),
            ("=x", None),
            ("1x", None),
            ("", None),
        ] {
            let line = format!("select-window -t {t}");
            match (works(&line), want) {
                (true, Some((a, d))) => {
                    let (act, p) = action_of(&line);
                    assert_eq!(
                        (act.as_str(), p["direction"].as_str()),
                        (a, Some(d)),
                        "{line}"
                    );
                }
                (false, None) => {}
                (w, x) => panic!("{line}: works {w}, expected {x:?}"),
            }
        }
        for t in [
            "+2", "-1", "{next}", ":.{last}", "%5", "sess:.+", "1", ":.2", "!", "",
        ] {
            assert!(
                !works(&format!("select-pane -t {t}")),
                "select-pane -t {t:?}"
            );
        }
        for t in [":.+", ".+", "+", ":.-", "-"] {
            assert!(works(&format!("select-pane -t {t}")), "select-pane -t {t}");
        }
        // More than one place to go, or none.
        assert!(!works("select-pane -L -R"));
        assert!(!works("select-pane"));
        assert!(!works("select-window"));
        assert!(!works("select-window -n -p"));
        assert!(!works("select-pane -L -t :.+"));
    }

    #[test]
    fn the_four_spots_of_the_fifth_look_are_left_out() {
        // `even-...` only under the names tmux has.
        assert!(works("select-layout even-horizontal") && works("select-layout even-vertical"));
        assert!(!works("select-layout even-foo") && !works("select-layout even-"));
        // A value flag given twice: neither counts.
        assert!(!works("select-window -t 1 -t 2"));
        assert!(!works("new-window -c #{pane_current_path} -c /tmp"));
        // Only one optional `:` in front of a window.
        for t in [":=3", "=3", "::3", ":-3"] {
            assert!(!works(&format!("select-window -t {t}")), "{t}");
        }
        assert!(works("select-window -t 3") && works("select-window -t :3"));
        // `:+` is the next window, not a pane.
        assert!(!works("select-pane -t :+") && !works("select-pane -t :-"));
    }

    #[test]
    fn a_folder_other_than_the_current_one_is_left_out() {
        assert!(!works("new-window -c /tmp"));
        assert!(!works("split-window -h -c ~"));
        assert!(!works("new-window -n name"));
        assert!(!works("new-window -d"));
        assert!(!works("split-window -h -l 30"));
        assert!(!works("split-window -h -b"));
        assert!(!works("split-window -h -v"));
        assert!(!works("kill-pane -a"));
        assert!(!works("copy-mode -u"));
        assert!(!works("detach-client -a"));
        assert!(!works("select-layout -n"));
        assert!(!works("select-layout main-vertical"));
    }
}
