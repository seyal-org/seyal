//! The one reader of ssh command lines: the words of a running `ssh` (`panel_api/typed_ssh.rs`)
//! and a line a person typed or pasted (`host.read_address`, `remote.open_typed`).
//!
//! A typed line is split like a shell splits words (quotes and backslash) with no expansion at
//! all, then read as ssh reads it. Nothing is run and no file is read. Every refusal is a fixed
//! sentence, so nothing typed (a password least of all) is ever repeated.

use std::borrow::Cow;
use std::path::Path;

use crate::redact::carries_password;

/// Options that take no argument.
const FLAGS: &str = "246AaCfgKkMnNqsTtvXxYy";
/// Options that take one.
const WITH_VALUE: &str = "BbcDEeFIiJLlmOoPpRSwW";
/// With one of these a call opens no session in a terminal.
const NO_SESSION: &str = "GNVOQW";

/// Most bytes and words of a typed line.
const MAX_TEXT: usize = 4096;
const MAX_WORDS: usize = 64;
/// Most bytes of a host or user name.
const MAX_NAME: usize = 255;
/// The reply lists at most this many other options, each of at most this many characters.
const MAX_OTHER: usize = 16;
const MAX_OTHER_CHARS: usize = 64;
/// The longest saved-host label (`Profile::validate`), with room left for a `-NN` suffix.
const MAX_STEM: usize = 57;

/// One option letter with its value, when it takes one.
pub(crate) struct Opt<'a> {
    pub letter: char,
    pub value: Option<&'a str>,
}

/// What the person asked `ssh` to reach.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Destination {
    pub host: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    /// `-o HostName=`: where the connection goes instead of `host`.
    pub hostname: Option<String>,
}

/// The words after the program, as ssh reads them.
pub(crate) struct Words<'a> {
    pub options: Vec<Opt<'a>>,
    pub target: Option<&'a str>,
    /// How many of `options` come before the target (ssh keeps the first value it is given).
    pub before_target: usize,
    /// Words follow the destination and its options: the remote command.
    pub command: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ScanError {
    NoSession,
    /// A letter this does not know, or an option without its value.
    Unknown,
}

/// The option of the cluster `letters` (`-vF` is `vF`) whose value is the next word.
pub(crate) fn value_follows(letters: &str) -> Option<char> {
    let (at, letter) = letters
        .char_indices()
        .find(|(_, c)| WITH_VALUE.contains(*c))?;
    (at + letter.len_utf8() == letters.len()).then_some(letter)
}

/// Reads the words that follow the program name.
pub(crate) fn scan<'a>(words: impl IntoIterator<Item = &'a str>) -> Result<Words<'a>, ScanError> {
    scan_options(words, NO_SESSION)
}

/// A workflow can reach a server without opening a terminal session.
pub(crate) fn scan_connection<'a>(
    words: impl IntoIterator<Item = &'a str>,
) -> Result<Words<'a>, ScanError> {
    scan_options(words, "GVQ")
}

fn scan_options<'a>(
    words: impl IntoIterator<Item = &'a str>,
    disallowed: &str,
) -> Result<Words<'a>, ScanError> {
    let mut words = words.into_iter();
    let mut out = Words {
        options: Vec::new(),
        target: None,
        before_target: 0,
        command: false,
    };
    let mut options = true;
    while let Some(word) = words.next() {
        if options && word == "--" {
            options = false;
            continue;
        }
        let Some(letters) = word.strip_prefix('-').filter(|l| options && !l.is_empty()) else {
            if out.target.is_some() {
                out.command = true;
                break; // The remote command starts here; its words are not ssh's.
            }
            out.target = Some(word);
            out.before_target = out.options.len();
            continue;
        };
        for (at, letter) in letters.char_indices() {
            if disallowed.contains(letter) {
                return Err(ScanError::NoSession);
            }
            if FLAGS.contains(letter) {
                out.options.push(Opt {
                    letter,
                    value: None,
                });
                continue;
            }
            if !WITH_VALUE.contains(letter) {
                return Err(ScanError::Unknown);
            }
            let rest = &letters[at + letter.len_utf8()..];
            let value = if rest.is_empty() {
                words.next().ok_or(ScanError::Unknown)?
            } else {
                rest
            };
            out.options.push(Opt {
                letter,
                value: Some(value),
            });
            break;
        }
    }
    Ok(out)
}

/// The user and port ssh signs in with: it keeps the first value given for each, in the order
/// `-l`, `-p`, `-o User`, `-o Port` and the destination stand. The one reading of a running
/// `ssh`, for the pane's row and for the remembered route. Values are as written, unchecked.
pub(crate) fn login<'b>(
    read: &Words<'b>,
    target: &'b Target<'_>,
) -> (Option<&'b str>, Option<&'b str>) {
    let (mut user, mut port) = (None, None);
    for at in 0..=read.options.len() {
        if at == read.before_target {
            user = user.or(target.user.as_deref());
            port = port.or(target.port);
        }
        let Some(option) = read.options.get(at) else {
            break;
        };
        let Some(value) = option.value else {
            continue;
        };
        let (key, value) = match option.letter {
            'l' => ("user", value),
            'p' => ("port", value),
            'o' => keyword(value).unwrap_or(("", value)),
            _ => continue,
        };
        if key.eq_ignore_ascii_case("user") {
            user = user.or(Some(value));
        } else if key.eq_ignore_ascii_case("port") {
            port = port.or(Some(value));
        }
    }
    (user, port)
}

/// `-o Key=value`, `Key value` and `Key = value` are all accepted by ssh.
pub(crate) fn keyword(value: &str) -> Option<(&str, &str)> {
    // As `ssh` splits a line of its config: blanks and one `=` may lead, a keyword or a value
    // may stand in quotes, and a blank, an `=` or a quote ends the keyword.
    let rest = value.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    let (key, rest) = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?,
        None => {
            let end = rest.find(|c: char| c == '=' || c == '"' || c.is_whitespace());
            rest.split_at(end.unwrap_or(rest.len()))
        }
    };
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim();
    let value = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?.0,
        None => rest,
    };
    Some((key, value))
}

/// A host name or address, without the trailing dot of a fully qualified name.
pub(crate) fn plain_name(host: &str) -> Option<String> {
    let host = host.strip_suffix('.').unwrap_or(host);
    let ok = !host.is_empty()
        && host.len() <= 255
        && host
            .chars()
            .all(|c| c.is_alphanumeric() || ".-_:%".contains(c));
    ok.then(|| host.to_owned())
}

/// `host` as written, root dot and all, when it is a plain name or address: what is kept, shown
/// and run. [`plain_name`] is for comparing.
pub(crate) fn written_name(host: &str) -> Option<String> {
    plain_name(host).map(|_| host.to_owned())
}

/// A destination word taken apart: `[user@]host`, or `ssh://[user@]host[:port][/]`.
pub(crate) struct Target<'a> {
    pub uri: bool,
    /// Everything before the last `@`: a `:` in it would be a password.
    pub user: Option<Cow<'a, str>>,
    pub host: &'a str,
    pub port: Option<&'a str>,
    /// Text after a bracketed URI host that is not a port.
    pub junk: bool,
}

/// `None` for a URI with an unclosed bracket.
pub(crate) fn split_target(word: &str) -> Option<Target<'_>> {
    let mut rest = word;
    let uri = word.strip_prefix("ssh://");
    if let Some(r) = uri {
        rest = r.strip_suffix('/').unwrap_or(r);
    }
    let (user, mut host) = match rest.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, rest),
    };
    // Every check is made on the name ssh will use.
    let user = match user {
        Some(user) if uri.is_some() => Some(Cow::Owned(uri_user(user)?)),
        user => user.map(Cow::Borrowed),
    };
    let (mut port, mut junk) = (None, false);
    if uri.is_some() {
        if let Some(inner) = host.strip_prefix('[') {
            let (name, after) = inner.split_once(']')?;
            port = after.strip_prefix(':');
            junk = port.is_none() && !after.is_empty();
            host = name;
        } else if let Some((name, p)) = host.split_once(':') {
            port = Some(p);
            host = name;
        }
    }
    Some(Target {
        uri: uri.is_some(),
        user,
        host,
        port,
        junk,
    })
}

/// The user name of an `ssh://` URI as ssh reads it: what follows a `;` dropped, `%xx` decoded
/// and `+` a space. `None` where ssh refuses it, and for a name holding what cannot be seen.
fn uri_user(raw: &str) -> Option<String> {
    if raw.contains('@') {
        return None;
    }
    let raw = raw.split(';').next().unwrap_or_default();
    let mut out = Vec::new();
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'+' => b' ',
            b'%' => {
                let digit = |b: Option<u8>| char::from(b?).to_digit(16);
                let (high, low) = (digit(bytes.next())?, digit(bytes.next())?);
                u8::try_from(high * 16 + low).ok().filter(|b| *b != 0)?
            }
            b => b,
        });
    }
    let name = String::from_utf8(out).ok()?;
    (!name.is_empty() && !name.chars().any(is_hidden)).then_some(name)
}

/// A character that cannot be seen or that reorders what is around it: controls, zero-width and
/// bidirectional formats, line separators. A name or address holding one is refused whole.
pub(crate) fn is_hidden(c: char) -> bool {
    c.is_control() || crate::redact::is_invisible(c)
}

/// Whether `text` holds a hidden character. With `joiners`, the zero width joiner and
/// non-joiner are allowed between two characters that can be seen.
pub(crate) fn holds_hidden(text: &str, joiners: bool) -> bool {
    let seen = |c: Option<char>| c.is_some_and(|c| !c.is_whitespace() && !is_hidden(c));
    let mut before = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let joins = joiners
            && matches!(c, '\u{200c}' | '\u{200d}')
            && seen(before)
            && seen(chars.peek().copied());
        if is_hidden(c) && !joins {
            return true;
        }
        before = Some(c);
    }
    false
}

/// What the person reads when a saved field holds such a character; it repeats nothing.
pub(crate) const HIDDEN: &str = "That text holds characters that cannot be seen. Type it again.";

/// Why a typed line is not one ssh call. Carries nothing that was typed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    Empty,
    MoreThanOne,
    NotSsh,
    Port,
    Password,
    Invalid,
    NoSession,
}

impl Refusal {
    /// The sentence the person reads.
    pub(crate) fn message(&self) -> &'static str {
        match self {
            Refusal::Empty => "Type an address like ops@10.0.4.21.",
            Refusal::MoreThanOne => {
                "That looks like more than one command. Paste one ssh command, or just the address."
            }
            Refusal::NotSsh => "Start with the address, or with ssh.",
            Refusal::Port => "Port must be 1 to 65535.",
            Refusal::Password => {
                "An address cannot carry a password. ssh will ask for it in the pane."
            }
            Refusal::Invalid => "That address is not valid.",
            Refusal::NoSession => "That ssh command opens no session.",
        }
    }
}

/// Splits a line into words as a shell does, expanding nothing. Anything a shell would read as
/// more than one command, or would expand with `$` or a backtick, is refused.
fn split(line: &str) -> Result<Vec<String>, Refusal> {
    split_words(line, false)
}

/// Split literal command words, allowing shell comments before and after the command.
pub(crate) fn split_command(mut line: &str) -> Result<Vec<String>, Refusal> {
    line = line.trim_start();
    while line.starts_with('#') {
        let Some((_, rest)) = line.split_once('\n') else {
            return Ok(Vec::new());
        };
        line = rest.trim_start();
    }
    split_words(line.trim_end(), true)
}

fn split_words(line: &str, shell_comments: bool) -> Result<Vec<String>, Refusal> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = line.chars();
    let newline = |c: char| c == '\n' || c == '\r';
    while let Some(c) = chars.next() {
        match c {
            ' ' => words.extend(word.take()),
            '#' if shell_comments && word.is_none() => break,
            '\'' => {
                let w = word.get_or_insert_default();
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) if newline(c) => return Err(Refusal::Invalid),
                        Some(c) => w.push(c),
                        None => return Err(Refusal::MoreThanOne),
                    }
                }
            }
            '"' => {
                let w = word.get_or_insert_default();
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(c @ ('"' | '\\' | '$' | '`')) => w.push(c),
                            Some(c) if newline(c) => return Err(Refusal::Invalid),
                            Some(c) => w.extend(['\\', c]),
                            None => return Err(Refusal::MoreThanOne),
                        },
                        Some('$' | '`') | None => return Err(Refusal::MoreThanOne),
                        Some(c) if newline(c) => return Err(Refusal::Invalid),
                        Some(c) => w.push(c),
                    }
                }
            }
            '\\' => match chars.next() {
                Some(c) if !newline(c) => word.get_or_insert_default().push(c),
                _ => return Err(Refusal::MoreThanOne),
            },
            '$' | '`' | ';' | '|' | '&' | '<' | '>' | '(' | ')' | '\n' | '\r' => {
                return Err(Refusal::MoreThanOne);
            }
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    Ok(words)
}

/// A typed line read back as fields.
#[derive(Debug)]
pub(crate) struct Address {
    /// The words for ssh, after the optional leading `ssh`, unchanged and in order.
    pub words: Vec<String>,
    /// The line starts with `ssh` or carries an option.
    pub command: bool,
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
    /// `-o HostName=`: where the connection goes instead of `host`.
    pub hostname: Option<String>,
    pub jump: Option<String>,
    pub identity_file: Option<String>,
    pub config_file: Option<String>,
    /// Every other option, masked and bounded.
    pub other: Vec<String>,
    pub other_count: usize,
    pub remote_command: bool,
}

impl Address {
    /// `[user@]host[:port]`; the port only when it is not 22.
    pub(crate) fn display(&self) -> String {
        let user = self
            .user
            .as_ref()
            .map(|u| format!("{u}@"))
            .unwrap_or_default();
        match self.port.filter(|p| *p != 22) {
            Some(port) if self.host.contains(':') && !self.host.starts_with('[') => {
                format!("{user}[{}]:{port}", self.host)
            }
            Some(port) => format!("{user}{}:{port}", self.host),
            None => format!("{user}{}", self.host),
        }
    }

    /// The last path component of the identity file, for a short label.
    pub(crate) fn key_name(&self) -> Option<String> {
        let file = self.identity_file.as_deref()?;
        Path::new(file)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
    }
}

fn host_ok(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= MAX_NAME
        && !host.starts_with('-')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:%[]-".contains(c))
}

fn user_of(user: &str) -> Result<String, Refusal> {
    // `%3A` too: `ssh` takes it literally here, and reads it as `:` in a URI.
    if user.contains(':') || user.to_ascii_lowercase().contains("%3a") {
        return Err(Refusal::Password);
    }
    let ok = !user.is_empty()
        && user.len() <= MAX_NAME
        && !user.starts_with('-')
        && !user.chars().any(|c| c.is_whitespace() || c == '/');
    ok.then(|| user.to_owned()).ok_or(Refusal::Invalid)
}

fn port_of(port: &str) -> Result<u16, Refusal> {
    port.parse().ok().filter(|p| *p != 0).ok_or(Refusal::Port)
}

/// A jump list, held to the rule of a saved host's `proxy_jump`.
fn jump_of(jump: &str) -> Result<String, Refusal> {
    no_password(jump)?;
    let jump = plain_jump(jump);
    crate::remote::profile::valid_jump(&jump)
        .then_some(jump)
        .ok_or(Refusal::Invalid)
}

/// A hop written as `ssh://[user@]host[:port]` is kept without the scheme: ssh reads both.
pub(crate) fn plain_jump(jump: &str) -> String {
    let hops: Vec<String> = jump.split(',').map(plain_hop).collect();
    hops.join(",")
}

/// One hop without its scheme; left as written where that would not say the same, so that the
/// rule of a saved jump refuses it.
fn plain_hop(hop: &str) -> String {
    let Some(rest) = hop.strip_prefix("ssh://") else {
        return hop.to_owned();
    };
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let Some((raw, at)) = rest.rsplit_once('@') else {
        return rest.to_owned();
    };
    match uri_user(raw) {
        Some(user) if !user.contains([',', '@']) => format!("{user}@{at}"),
        _ => hop.to_owned(),
    }
}

/// Whether a jump list carries a password, or cannot be read well enough to say it does not.
pub(crate) fn has_password(hops: &str) -> bool {
    no_password(hops).is_err()
}

/// Refuses `user:password@host` in a comma-separated list of hops.
fn no_password(hops: &str) -> Result<(), Refusal> {
    for hop in hops.split(',') {
        let secret = carries_password(hop)
            || hop.starts_with("ssh://") && {
                let read = split_target(hop).ok_or(Refusal::Invalid)?;
                read.user.is_some_and(|u| u.contains(':'))
            };
        if secret {
            return Err(Refusal::Password);
        }
    }
    Ok(())
}

/// One word with a secret-looking `name=value` inside it masked, however deeply it is nested
/// (`SetEnv=TOKEN=…`).
fn mask_word(word: &str) -> String {
    if !word.contains('=') {
        return word.to_owned();
    }
    let gap = |c: char| c == '=' || c.is_whitespace();
    let mut from = 0;
    for (at, c) in word.char_indices().filter(|(_, c)| gap(*c)) {
        let name = word[from..at].to_ascii_lowercase();
        if ["token", "password", "passwd", "secret", "key"]
            .iter()
            .any(|s| name.contains(s))
        {
            return format!("{}=***", &word[..at]);
        }
        from = at + c.len_utf8();
    }
    word.to_owned()
}

/// Words as one line for a record or a reply, with credentials masked.
pub(crate) fn masked<'a>(words: impl IntoIterator<Item = &'a str>) -> String {
    let line: Vec<String> = words.into_iter().map(mask_word).collect();
    crate::activity::redact(&line.join(" "))
}

/// `[user@]host:port` typed alone, as the words ssh reads it by. ssh takes no port in that form,
/// and a person who writes it means nothing else. A `ssh ` line is left exactly as written.
fn host_and_port(word: &str) -> Option<Vec<String>> {
    if let Some(read) = bracketed(word) {
        return Some(read);
    }
    let (address, port) = word.rsplit_once(':')?;
    let host = address.rsplit('@').next()?;
    let plain = !word.contains("://") && !address.contains(':') && host_ok(host);
    (plain && port_of(port).is_ok())
        .then(|| vec!["-p".to_owned(), port.to_owned(), address.to_owned()])
}

/// `[user@][ipv6]:port`, as [`Address::display`] writes it.
fn bracketed(word: &str) -> Option<Vec<String>> {
    let (user, rest) = match word.rsplit_once('@') {
        Some((user, rest)) => (&word[..=user.len()], rest),
        None => ("", word),
    };
    let (host, port) = rest.strip_prefix('[')?.split_once("]:")?;
    let plain = !word.contains("://") && host.contains(':') && host_ok(host);
    (plain && port_of(port).is_ok())
        .then(|| vec!["-p".to_owned(), port.to_owned(), format!("{user}{host}")])
}

/// Reads one typed or pasted line.
pub(crate) fn parse(text: &str) -> Result<Address, Refusal> {
    if text.len() > MAX_TEXT {
        return Err(Refusal::Invalid);
    }
    // Only ordinary space and line ends around the text are dropped before it is looked at;
    // a line end inside it is refused by the splitting.
    let text = text.trim_matches([' ', '\t', '\r', '\n']);
    if text
        .chars()
        .any(|c| !matches!(c, '\n' | '\r') && is_hidden(c))
    {
        return Err(Refusal::Invalid);
    }
    let text = text.trim();
    let mut words = split(text)?;
    if words.len() > MAX_WORDS {
        return Err(Refusal::Invalid);
    }
    let ssh = words.first().is_some_and(|w| w == "ssh");
    if ssh {
        words.remove(0);
    }
    let mut with_port = false;
    if !ssh
        && let [only] = words.as_slice()
        && let Some(read) = host_and_port(only)
    {
        words = read;
        with_port = true;
    }
    if words.is_empty() {
        return Err(Refusal::Empty);
    }
    let bare = |w: &str| !w.contains('@') && !w.starts_with('-');
    if !ssh && bare(&words[0]) && words.get(1).is_some_and(|w| !w.starts_with('-')) {
        return Err(Refusal::NotSsh);
    }
    let read = scan(words.iter().map(String::as_str)).map_err(|e| match e {
        ScanError::NoSession => Refusal::NoSession,
        ScanError::Unknown => Refusal::Invalid,
    })?;
    let target = read.target.ok_or(Refusal::Empty)?;
    if !ssh && read.command && !target.contains('@') {
        return Err(Refusal::NotSsh);
    }
    let target = split_target(target).ok_or(Refusal::Invalid)?;
    // A single `:` outside a URI is `host:port`, which ssh does not read.
    let loose = !target.uri
        && (target.host.matches(':').count() == 1
            || target.host.starts_with('[') && !target.host.ends_with(']'));
    if target.junk {
        return Err(Refusal::Invalid);
    }
    let target_user = target.user.as_deref().map(user_of).transpose()?;
    if !host_ok(target.host) || loose {
        return Err(Refusal::Invalid);
    }
    let target_port = target.port.map(port_of).transpose()?;

    let (mut user, mut port, mut hostname) = (None, None, None);
    let (mut jump, mut identity_file, mut config_file) = (None, None, None);
    let mut other = Vec::new();
    for at in 0..=read.options.len() {
        if at == read.before_target {
            user = user.or_else(|| target_user.clone());
            port = port.or(target_port);
        }
        let Some(option) = read.options.get(at) else {
            break;
        };
        let value = option.value.unwrap_or_default();
        // An explicit local control socket path can have colons in its directories.
        // Check the socket name itself, and check address-shaped values as a whole.
        let checked = if option.letter == 'S'
            && ["/", "~/", "./", "../"]
                .iter()
                .any(|prefix| value.starts_with(prefix))
            && !value.contains("://")
        {
            value.rsplit('/').next().unwrap_or(value)
        } else {
            value
        };
        // The options that take a file, an address or a forward.
        if "iFESbLRDwW".contains(option.letter) && carries_password(checked) {
            return Err(Refusal::Password);
        }
        match option.letter {
            'l' => {
                let u = user_of(value)?;
                user = user.or(Some(u));
                continue;
            }
            'p' => {
                let p = port_of(value)?;
                port = port.or(Some(p));
                continue;
            }
            'J' if jump.is_none() => {
                jump = Some(jump_of(value)?);
                continue;
            }
            'i' if identity_file.is_none() => {
                identity_file = Some(value.to_owned());
                continue;
            }
            'F' => {
                config_file = Some(value.to_owned());
                continue;
            }
            'J' => no_password(value)?,
            'o' => {
                // One that cannot be read may say anything.
                let (key, v) = keyword(value).ok_or(Refusal::Invalid)?;
                {
                    if key.eq_ignore_ascii_case("user") {
                        let u = user_of(v)?;
                        user = user.or(Some(u));
                        continue;
                    }
                    if key.eq_ignore_ascii_case("port") {
                        let p = port_of(v)?;
                        port = port.or(Some(p));
                        continue;
                    }
                    if key.eq_ignore_ascii_case("proxyjump") {
                        no_password(v)?;
                    }
                    if key.eq_ignore_ascii_case("hostname") {
                        no_password(v)?;
                        let v = v.strip_suffix('.').unwrap_or(v);
                        hostname = hostname.or_else(|| Some(v.to_owned()));
                    }
                }
            }
            _ => {}
        }
        // Letters and keywords only: a value is never repeated.
        let keyword = option
            .value
            .filter(|_| option.letter == 'o')
            .and_then(keyword);
        other.push(match keyword {
            Some((key, _)) => format!("-o {key}"),
            None => format!("-{}", option.letter),
        });
    }
    let command = ssh || !with_port && !read.options.is_empty();
    let other_count = other.len();
    let other = other
        .iter()
        .take(MAX_OTHER)
        .map(|o| crate::activity::plain(&crate::activity::redact(o), MAX_OTHER_CHARS))
        .collect();
    let host = target.host.to_owned();
    let remote_command = read.command;
    Ok(Address {
        command,
        user,
        host,
        port,
        hostname,
        jump,
        identity_file,
        config_file,
        other,
        other_count,
        remote_command,
        words,
    })
}

/// The identity file as the absolute path a saved host accepts: a leading `~/` joined to `home`
/// as text, an absolute path kept, nothing for any other path. No file is read.
pub(crate) fn identity_path(file: &str, home: Option<&Path>) -> Option<String> {
    let path = match file.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", home?.to_str()?.trim_end_matches('/')),
        None => file.to_owned(),
    };
    let ok = path.starts_with('/') && path.len() <= 1024 && !path.contains(',');
    ok.then_some(path)
}

/// A label for a host saved from this address: the first label of a host name, the whole text of
/// an IP address, with `-2`, `-3`, … while it is taken.
pub(crate) fn suggested_name(host: &str, taken: impl Fn(&str) -> bool) -> String {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let address = bare.contains(':') || bare.parse::<std::net::IpAddr>().is_ok();
    let first = host.split('.').next().filter(|s| !s.is_empty());
    let stem = if address { host } else { first.unwrap_or(host) };
    // A host is ASCII (`host_ok`), so any byte count is a character boundary.
    let stem: String = stem.chars().take(MAX_STEM).collect();
    let mut name = stem.clone();
    let mut n = 1u32;
    while taken(&name) {
        n += 1;
        name = format!("{stem}-{n}");
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_shown_for_an_ipv6_address_and_port_reads_back() {
        for line in ["ssh -p 2222 -l ops fe80::1", "ssh -p 2222 2001:db8::7"] {
            let shown = read(line).display();
            let back = read(&shown);
            assert_eq!(back.display(), shown, "{line}");
            assert_eq!(back.port, Some(2222));
            assert!(!back.command, "{shown}");
        }
        assert_eq!(read("ops@[fe80::1]:2222").host, "fe80::1");
        for bad in ["[fe80::1]:0", "ops:pw@[::1]:22"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    fn read(line: &str) -> Address {
        parse(line).unwrap_or_else(|e| panic!("{line}: {e:?}"))
    }

    fn refused(line: &str) -> Refusal {
        parse(line).expect_err(line)
    }

    #[test]
    fn an_address_alias_and_a_whole_command_read_to_the_same_fields() {
        type Row = (
            &'static str,
            bool,
            Option<&'static str>,
            &'static str,
            Option<u16>,
        );
        let table: &[Row] = &[
            ("deploy@10.0.4.41", false, Some("deploy"), "10.0.4.41", None),
            (
                "ssh deploy@10.0.4.41",
                true,
                Some("deploy"),
                "10.0.4.41",
                None,
            ),
            (" web \n", false, None, "web", None),
            (
                "ssh -p 2222 deploy@web.example.com",
                true,
                Some("deploy"),
                "web.example.com",
                Some(2222),
            ),
            (
                "ssh -i ~/.ssh/ci -p 2222 ops@10.0.4.41",
                true,
                Some("ops"),
                "10.0.4.41",
                Some(2222),
            ),
            (
                "ssh://me@[fe80::1]:2022/",
                false,
                Some("me"),
                "fe80::1",
                Some(2022),
            ),
            (
                "ssh -o User=a -o Port=5 b@h -p 6",
                true,
                Some("a"),
                "h",
                Some(5),
            ),
            (
                "ssh -p 7 ssh://u@h:9 -l other",
                true,
                Some("u"),
                "h",
                Some(7),
            ),
        ];
        for (line, command, user, host, port) in table {
            let a = read(line);
            assert_eq!(
                (a.command, a.user.as_deref(), a.host.as_str(), a.port),
                (*command, *user, *host, *port),
                "{line}"
            );
        }
        let a = read("ssh -i ~/.ssh/ci -p 2222 ops@10.0.4.41");
        assert_eq!(a.key_name().as_deref(), Some("ci"));
        assert_eq!(a.identity_file.as_deref(), Some("~/.ssh/ci"));
        assert_eq!(a.display(), "ops@10.0.4.41:2222");
        assert_eq!(read("ssh -p 22 h").display(), "h");
        assert_eq!(
            read("ssh://me@[fe80::1]:2022/").display(),
            "me@[fe80::1]:2022"
        );
        let a = read("ssh -J bastion host uptime -p");
        assert_eq!(a.jump.as_deref(), Some("bastion"));
        assert!(a.remote_command && a.other.is_empty());
        let a = read("-i \"/Users/a/my keys\" -F '/c d' -o HostName=db.example me@h -p 1");
        assert_eq!(a.identity_file.as_deref(), Some("/Users/a/my keys"));
        assert_eq!(a.config_file.as_deref(), Some("/c d"));
        assert_eq!(a.hostname.as_deref(), Some("db.example"));
        assert_eq!(a.other, ["-o HostName"]);
        assert_eq!(refused("me@h\\ x"), Refusal::Invalid);
        assert_eq!(
            read("ssh  -o 'ProxyCommand=nc %h %p' h").words,
            ["-o", "ProxyCommand=nc %h %p", "h"]
        );
    }

    #[test]
    fn more_than_one_command_is_refused() {
        for m in ["$", "`", ";", "|", "&", "<", ">", "(", ")"] {
            assert_eq!(
                refused(&format!("ssh h {m} x")),
                Refusal::MoreThanOne,
                "{m}"
            );
        }
        for line in [
            "ssh a\nb",
            "ssh a\r\nrm",
            "ssh h \\\n-v",
            "ssh 'h",
            "ssh \"h",
            "ssh h \\",
            "ssh h \"$HOME\"",
        ] {
            assert_eq!(refused(line), Refusal::MoreThanOne, "{line:?}");
        }
        assert!(read("ssh h 'a; b | $c'").remote_command);
        for line in ["ls -la /srv", "uptime now", "curl -v web"] {
            assert!(
                matches!(refused(line), Refusal::NotSsh | Refusal::Invalid),
                "{line}"
            );
        }
        assert_eq!(refused("web uptime"), Refusal::NotSsh);
        assert_eq!(refused("/usr/bin/ssh web"), Refusal::NotSsh);
        for line in ["", "  ", "ssh", "ssh -v", "ssh -p 2"] {
            assert_eq!(refused(line), Refusal::Empty, "{line:?}");
        }
        for line in [
            "ssh -p 0 h",
            "ssh -p 65536 h",
            "ssh -p x h",
            "ssh -o Port=no h",
        ] {
            assert_eq!(refused(line), Refusal::Port, "{line}");
        }
        for line in [
            "ssh -z h",
            "ssh -p",
            "ssh h:22",
            "ssh -J 'a b' h",
            "ssh ssh://[::1",
        ] {
            assert_eq!(refused(line), Refusal::Invalid, "{line}");
        }
    }

    #[test]
    fn an_address_may_carry_its_port() {
        let a = parse("ops@10.0.4.41:2222").unwrap();
        assert_eq!(
            (a.host.as_str(), a.port, a.command),
            ("10.0.4.41", Some(2222), false)
        );
        assert_eq!((a.user.as_deref(), a.other_count), (Some("ops"), 0));
        assert_eq!(a.words, ["-p", "2222", "ops@10.0.4.41"], "as ssh reads it");
        assert_eq!(parse(&a.display()).unwrap().words, a.words);
        assert_eq!(refused("h:70000"), Refusal::Invalid);
    }

    #[test]
    fn a_password_is_refused_and_never_echoed() {
        for line in [
            "ssh://me:hunter2@h",
            "me:hunter2@h",
            "ssh -l me:hunter2 h",
            "ssh -J me:hunter2@b h",
            "ssh -o ProxyJump=a,me:hunter2@b h",
            "ssh -o User=me:hunter2 h",
        ] {
            let e = refused(line);
            assert_eq!(e, Refusal::Password, "{line}");
            assert!(!format!("{e:?} {}", e.message()).contains("hunter2"));
        }
    }

    #[test]
    fn bounds_hold() {
        for line in [
            "a".repeat(4097),
            format!("ssh h{}", " x".repeat(64)),
            "a".repeat(256),
            "ssh h\u{1b}".into(),
            "ssh h\u{202e}".into(),
            "ssh h 'a\nb'".into(),
            "ssh ho*st".into(),
        ] {
            assert_eq!(refused(&line), Refusal::Invalid, "{line:?}");
        }
        assert!(parse(&"a".repeat(255)).is_ok());
        assert!(parse(&format!("ssh h{}", " x".repeat(62))).is_ok());
    }

    #[test]
    fn calls_that_open_no_session_are_refused() {
        for line in [
            "ssh -G h",
            "ssh -V",
            "ssh -Q cipher",
            "ssh -O exit h",
            "ssh -W h:22 jump",
            "ssh -vN -L 8080:localhost:80 h",
        ] {
            assert_eq!(refused(line), Refusal::NoSession, "{line}");
        }
    }

    #[test]
    fn the_suggested_name_is_a_valid_unused_label() {
        let free = |_: &str| false;
        assert_eq!(suggested_name("web.example.com", free), "web");
        assert_eq!(suggested_name("10.0.4.33", free), "10.0.4.33");
        assert_eq!(suggested_name("fe80::1", free), "fe80::1");
        assert_eq!(
            suggested_name("web.example.com", |n| n == "web" || n == "web-2"),
            "web-3"
        );
        let long = suggested_name(&"a".repeat(255), |n| n.len() == MAX_STEM);
        assert!(long.len() <= 64 && long.ends_with("-2"), "{long}");
    }

    #[test]
    fn identity_path_is_absolute_or_null_and_no_file_is_read() {
        // A home that does not exist: the path is joined as text.
        let home = Path::new("/nonexistent/home");
        let at = |f: &str| identity_path(f, Some(home));
        assert_eq!(
            at("~/.ssh/ci").as_deref(),
            Some("/nonexistent/home/.ssh/ci")
        );
        assert_eq!(at("/k/ci").as_deref(), Some("/k/ci"));
        for f in ["keys/ci", "~other/ci", "~", "/a,b"] {
            assert_eq!(at(f), None, "{f}");
        }
        assert_eq!(identity_path("~/k", None), None);
        let p = crate::remote::profile::Profile {
            label: "a".into(),
            host: "h".into(),
            identity_file: at("~/.ssh/ci"),
            ..Default::default()
        };
        p.validate().unwrap();
    }

    #[test]
    fn unknown_options_are_listed_redacted_and_bounded() {
        let a = read("ssh -o SetEnv=TOKEN=abc123def -o 'SetEnv DB_PASSWORD=x y' h");
        assert_eq!(a.other, ["-o SetEnv", "-o SetEnv"]);
        assert!(!masked(a.words.iter().map(String::as_str)).contains("abc123"));
        let a = read(&format!("ssh{} h", " -o ServerAliveInterval=30".repeat(20)));
        assert_eq!((a.other.len(), a.other_count), (16, 20));
        assert_eq!(a.other[0], "-o ServerAliveInterval");
        let a = read(&format!("ssh -o ProxyCommand={} h", "x".repeat(200)));
        assert_eq!(a.other, ["-o ProxyCommand"]);
    }

    #[test]
    fn a_jump_written_as_a_uri_is_read() {
        for (line, jump) in [
            (
                "ssh -J ssh://ops@bastion.example:2222 db",
                "ops@bastion.example:2222",
            ),
            (
                "ssh -J ssh://a.example,ssh://me@b.example db",
                "a.example,me@b.example",
            ),
            ("ssh -J me@b.example:22 db", "me@b.example:22"),
        ] {
            let read = parse(line).unwrap_or_else(|e| panic!("{line}: {e:?}"));
            assert_eq!(read.jump.as_deref(), Some(jump), "{line}");
            assert!(crate::remote::profile::valid_jump(jump));
        }
        for line in [
            "ssh -J ssh://me:pw@b.example db",
            "ssh -J ssh://b.example/x db",
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
    }
}
