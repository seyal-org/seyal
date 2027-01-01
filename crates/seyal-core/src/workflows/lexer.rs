use super::{fill::Shell, model::Error};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quote {
    None,
    Single,
    Double,
}

pub(super) struct Lexer {
    frames: Vec<Quote>,
    comment: bool,
    escaped: bool,
    shell: Shell,
}

impl Lexer {
    pub(super) fn new(shell: Shell) -> Self {
        Self {
            frames: vec![Quote::None],
            comment: false,
            escaped: false,
            shell,
        }
    }

    pub(super) fn quote(&self) -> Result<Option<char>, Error> {
        if self.comment || self.escaped {
            return Err(Error::State(
                "value reference is in a comment or escape; move it into a plain shell word",
            ));
        }
        Ok(match self.frames.last() {
            Some(Quote::None) => None,
            Some(Quote::Single) => Some('\''),
            Some(Quote::Double) => Some('"'),
            None => return Err(Error::State("invalid shell nesting; simplify the command")),
        })
    }
    pub(super) fn nested(&self) -> bool {
        self.frames.len() > 1
    }

    pub(super) fn scan(&mut self, source: &str) -> Result<(), Error> {
        let bytes = source.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            let next = bytes.get(i + 1).copied();
            if self.comment {
                if b == b'\n' {
                    self.comment = false;
                }
                i += 1;
                continue;
            }
            if self.escaped {
                self.escaped = false;
                i += 1;
                continue;
            }
            let current = self
                .frames
                .last_mut()
                .ok_or(Error::State("invalid shell nesting; simplify the command"))?;
            match *current {
                Quote::Single => {
                    if b == b'\\'
                        && matches!(self.shell, Shell::Fish)
                        && matches!(next, Some(b'\\' | b'\''))
                    {
                        self.escaped = true;
                    } else if b == b'\'' {
                        *current = Quote::None;
                    }
                }
                Quote::Double | Quote::None => {
                    if b == b'\\' {
                        self.escaped = true;
                    } else if b == b'"' {
                        *current = if *current == Quote::Double {
                            Quote::None
                        } else {
                            Quote::Double
                        };
                    } else if b == b'\'' && *current == Quote::None {
                        *current = Quote::Single;
                    } else if b == b'`' {
                        return Err(Error::State(
                            "backtick substitution is not supported; use a simple command or remove the value reference",
                        ));
                    } else if b == b'$' && matches!(next, Some(b'\'' | b'"' | b'{')) {
                        return Err(Error::State(
                            "special shell quoting or parameter expansion is not supported; move the value to a plain word",
                        ));
                    } else if b == b'$' && next == Some(b'(') {
                        if bytes.get(i + 2) == Some(&b'(') {
                            return Err(Error::State(
                                "arithmetic expansion is not supported; move the value to a plain word",
                            ));
                        }
                        if self.frames.len() >= 16 {
                            return Err(Error::Limit(
                                "shell nesting exceeds 16 levels; simplify the command",
                            ));
                        }
                        self.frames.push(Quote::None);
                        i += 1;
                    } else if *current == Quote::None {
                        if b == b'(' && next == Some(b'(') {
                            return Err(Error::State(
                                "arithmetic syntax is not supported with values; use a plain word",
                            ));
                        }
                        if b == b'(' && self.frames.len() > 1 {
                            return Err(Error::State(
                                "bare parentheses inside substitution are ambiguous; simplify the command",
                            ));
                        }
                        if (b == b'<' || b == b'>') && next == Some(b'(') {
                            return Err(Error::State(
                                "process substitution is not supported; move the value to a plain word",
                            ));
                        }
                        if b == b'<' && next == Some(b'<') {
                            return Err(Error::State(
                                "here documents are not supported with values; use an ordinary argument",
                            ));
                        }
                        if b == b'#'
                            && (i == 0
                                || bytes[i - 1].is_ascii_whitespace()
                                || matches!(bytes[i - 1], b';' | b'|' | b'&' | b'('))
                        {
                            self.comment = true;
                        }
                        if b == b')' && self.frames.len() > 1 {
                            self.frames.pop();
                        }
                    }
                }
            }
            i += 1;
        }
        Ok(())
    }

    pub(super) fn finish(&self) -> Result<(), Error> {
        if self.escaped || self.frames.len() != 1 || self.frames[0] != Quote::None {
            return Err(Error::State(
                "unfinished shell quote, escape or substitution; close it before running",
            ));
        }
        Ok(())
    }
}
