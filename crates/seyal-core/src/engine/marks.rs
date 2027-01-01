//! Marks in the byte stream: shell integration (OSC 133, prompt, command and output boundaries,
//! exit status; OSC 7, working directory) and a program's request for attention (OSC 9 and
//! OSC 777 `notify`).

/// Longest OSC body kept; a longer one is not one of ours.
const MAX_BODY: usize = 4096;
const COMMAND_BODY: usize = 3 * 16 * 1024 + 64;
/// Longest status payload passed on.
const MAX_STATUS: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    /// `OSC 133;A`: a prompt begins.
    PromptStart,
    /// Private shell command boundary, validated by the owning engine.
    CommandReport(String),
    /// `OSC 133;B`: the prompt ended; what is typed from here is the command line.
    InputStart,
    /// `OSC 133;C`: the command's output begins.
    OutputStart,
    /// `OSC 133;D;code`: the command finished.
    CommandEnd(Option<i32>),
    /// `OSC 7`: the shell's directory, as the host and the decoded path.
    Cwd { host: String, path: String },
    /// `OSC 7501;<json>`: a program's own status report (validated by the runtime, never trusted here).
    Status(String),
    /// `OSC 7502;kube;<0|1>`: whether the shell's KUBECONFIG still lists the pane's own file
    /// first (`kube.open_pane` panes). Terminal output can forge it until the next prompt.
    KubeFront(bool),
    /// `OSC 9;<text>` or `OSC 777;notify;<title>;<body>`: the program wants the user's attention.
    /// Only the request is kept, never its text (untrusted); it rings the bell like BEL does.
    Notify,
}

/// The latest command lifecycle report, independent of the visible scrollback.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ShellPhase {
    #[default]
    Unknown,
    Prompt,
    Running,
    Completed(Option<i32>),
}

#[derive(Default)]
enum State {
    #[default]
    Ground,
    Esc,
    Osc(Vec<u8>),
    /// An Escape inside an OSC: `\` ends it.
    OscEsc(Vec<u8>),
}

/// Finds the marks as bytes stream past, across chunk boundaries.
#[derive(Default)]
pub(crate) struct Scanner {
    state: State,
}

impl Scanner {
    /// Takes the next byte; returns an event when it ends one of our sequences.
    pub(crate) fn push(&mut self, byte: u8) -> Option<Event> {
        let state = std::mem::take(&mut self.state);
        match (state, byte) {
            (State::Ground | State::Esc, 0x1b) => self.state = State::Esc,
            (State::Esc, b']') => self.state = State::Osc(Vec::new()),
            (State::Esc | State::Ground, _) => {}
            (State::Osc(body), 0x07) => return parse(&body),
            (State::Osc(body), 0x1b) => self.state = State::OscEsc(body),
            // Cancelled by the terminal.
            (State::Osc(_), 0x18 | 0x1a) => {}
            (State::Osc(mut body), b) => {
                if body.len() < MAX_BODY
                    || (body.starts_with(b"7503;") && body.len() < COMMAND_BODY)
                {
                    body.push(b);
                    self.state = State::Osc(body);
                }
            }
            (State::OscEsc(body), b'\\') => return parse(&body),
            (State::OscEsc(_), b']') => self.state = State::Osc(Vec::new()),
            (State::OscEsc(_), 0x1b) => self.state = State::Esc,
            (State::OscEsc(_), _) => {}
        }
        None
    }
}

fn parse(body: &[u8]) -> Option<Event> {
    let text = std::str::from_utf8(body).ok()?;
    if let Some(report) = text.strip_prefix("7503;") {
        return Some(Event::CommandReport(report.to_owned()));
    }
    if let Some(rest) = text.strip_prefix("133;") {
        let mut parts = rest.split(';');
        return match parts.next()? {
            "A" => Some(Event::PromptStart),
            "B" => Some(Event::InputStart),
            "C" => Some(Event::OutputStart),
            "D" => Some(Event::CommandEnd(parts.next().and_then(|c| c.parse().ok()))),
            _ => None,
        };
    }
    if let Some(message) = text.strip_prefix("9;") {
        // `9;<number>[;...]` is one of ConEmu's commands (progress is 9;4, the working directory
        // 9;9), not a message; a message may not start that way.
        let digits = message.bytes().take_while(u8::is_ascii_digit).count();
        let command = digits > 0
            && digits <= 2
            && matches!(message.as_bytes().get(digits), None | Some(b';'));
        return (!message.is_empty() && !command).then_some(Event::Notify);
    }
    if text.strip_prefix("777;notify;").is_some() {
        return Some(Event::Notify);
    }
    match text {
        "7502;kube;0" => return Some(Event::KubeFront(false)),
        "7502;kube;1" => return Some(Event::KubeFront(true)),
        _ => {}
    }
    if let Some(body) = text.strip_prefix("7501;") {
        return (body.len() <= MAX_STATUS).then(|| Event::Status(body.to_owned()));
    }
    let uri = text.strip_prefix("7;")?.strip_prefix("file://")?;
    let (host, path) = uri.split_at(uri.find('/')?);
    // Reported text is untrusted: a host or path with control characters (a decoded %0a, %1b)
    // is not a directory name, and a host is a name, not a place to hide anything.
    let path = decode(path)?;
    if path.chars().any(char::is_control)
        || host.len() > 255
        || host.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    Some(Event::Cwd {
        host: host.to_owned(),
        path,
    })
}

/// Undoes `%xx` escapes.
pub(super) fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Whether a directory reported for `host` exists on this machine.
pub(crate) fn is_local(host: &str) -> bool {
    if host.is_empty() || host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let name = rustix::system::uname();
    let local = name.nodename().to_string_lossy();
    // macOS reports the short name in some places and the full one in others.
    let short = |h: &str| h.split('.').next().unwrap_or(h).to_ascii_lowercase();
    short(host) == short(&local)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(chunks: &[&[u8]]) -> Vec<Event> {
        let mut scanner = Scanner::default();
        chunks
            .iter()
            .flat_map(|c| c.iter())
            .filter_map(|b| scanner.push(*b))
            .collect()
    }

    #[test]
    fn reads_prompt_and_command_marks() {
        let got = events(&[
            b"\x1b]133;A\x07$ ls\r\n\x1b]133;C\x1b\\out\r\n",
            b"\x1b]133;D;2\x07\x1b]133;D\x07\x1b]133;D;x\x07",
        ]);
        assert_eq!(
            got,
            [
                Event::PromptStart,
                Event::OutputStart,
                Event::CommandEnd(Some(2)),
                Event::CommandEnd(None),
                Event::CommandEnd(None),
            ]
        );
    }

    #[test]
    fn marks_survive_being_split_and_ignore_other_sequences() {
        let got = events(&[
            b"\x1b[31mred\x1b]0;title\x07\x1b]13",
            b"3;A;k=s\x07\x1b]133;B\x07\x1b]133;Z\x07\x1b]1337;x\x07",
        ]);
        assert_eq!(got, [Event::PromptStart, Event::InputStart]);
        // A cancelled sequence yields nothing, and the next one still works.
        assert_eq!(
            events(&[b"\x1b]133;A\x18\x1b]133;C\x07"]),
            [Event::OutputStart]
        );
    }

    #[test]
    fn notifications_are_requests_for_attention_and_progress_is_not() {
        let got = events(&[
            b"\x1b]9;Codex: done\x07\x1b]9;3 files changed\x1b\\",
            b"\x1b]777;notify;Title;Body\x07\x1b]9;4;1;50\x07\x1b]9;9;\"/tmp\"\x07",
            b"\x1b]9;\x07\x1b]777;precmd\x07\x1b]9;12\x07\x1b]9;123 items\x07",
        ]);
        // Messages, even one starting with a number; not ConEmu's commands (9;4, 9;9, 9;12) or
        // empty ones. `9;123 items` has three digits, so it is a message.
        assert_eq!(
            got,
            [Event::Notify, Event::Notify, Event::Notify, Event::Notify]
        );
    }

    #[test]
    fn a_notification_split_across_chunks_still_counts_once() {
        let got = events(&[
            b"\x1b]9;hel",
            b"lo\x07",
            b"\x1b]777;noti",
            b"fy;a;b\x1b",
            b"\\",
        ]);
        assert_eq!(got, [Event::Notify, Event::Notify]);
    }

    #[test]
    fn reads_status_reports_bounded_and_split() {
        let got = events(&[b"\x1b]7501;{\"state\":", b"\"idle\"}\x07\x1b]7501;x\x1b\\"]);
        assert_eq!(
            got,
            [
                Event::Status("{\"state\":\"idle\"}".into()),
                Event::Status("x".into())
            ]
        );
        let long = format!("\x1b]7501;{}\x07", "a".repeat(2000));
        assert!(events(&[long.as_bytes()]).is_empty());
    }

    #[test]
    fn reads_the_working_directory() {
        let got = events(&[b"\x1b]7;file://host.local/Users/a%20b/c%C3%A9\x07"]);
        assert_eq!(
            got,
            [Event::Cwd {
                host: "host.local".into(),
                path: "/Users/a b/cé".into()
            }]
        );
        assert_eq!(
            events(&[b"\x1b]7;file:///tmp\x07"]),
            [Event::Cwd {
                host: String::new(),
                path: "/tmp".into()
            }]
        );
        // Not a file URL, or a broken escape: nothing.
        assert!(events(&[b"\x1b]7;http://x/y\x07\x1b]7;file:///a%zz\x07"]).is_empty());
        assert!(is_local("") && is_local("LocalHost"));
        assert!(!is_local("some-other-machine.example"));
    }

    /// Random bytes never panic the scanner and never make it keep more than one capped body.
    #[test]
    fn random_streams_stay_bounded() {
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let mut s = Scanner::default();
        let mut events = 0;
        for i in 0..2_000_000u32 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            // Mostly noise, with enough ESC ] and BEL to open and close sequences.
            let b = match x % 11 {
                0 => 0x1b,
                1 => b']',
                2 => 0x07,
                3 => b';',
                _ => (x >> 20) as u8,
            };
            if s.push(b).is_some() {
                events += 1;
            }
            if i % 100_000 == 0 {
                let held = match &s.state {
                    State::Osc(v) | State::OscEsc(v) => v.len(),
                    _ => 0,
                };
                assert!(held <= MAX_BODY, "held {held}");
            }
        }
        // An unterminated body never grows past the cap either.
        let mut s = Scanner::default();
        for b in b"\x1b]7;file:///"
            .iter()
            .chain(std::iter::repeat_n(&b'a', 1_000_000))
        {
            s.push(*b);
        }
        let held = match &s.state {
            State::Osc(v) => v.len(),
            _ => 0,
        };
        assert!(held <= MAX_BODY);
        let _ = events;
    }
}
