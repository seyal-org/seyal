//! Colour configuration shared by theme imports and terminal appearance discovery.

use std::collections::BTreeMap;

use crate::engine::{
    api::{Rgb, Theme},
    vt,
};

pub(crate) fn hex(v: &str) -> Option<Rgb> {
    let v = v.trim().trim_matches(['"', '\'']);
    let v = v
        .strip_prefix('#')
        .or_else(|| v.strip_prefix("0x"))
        .unwrap_or(v);
    if !v.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = |s: &str| u8::from_str_radix(s, 16).ok();
    match v.len() {
        6 => Some(Rgb(n(&v[0..2])?, n(&v[2..4])?, n(&v[4..6])?)),
        3 => {
            let d = |i: usize| n(&format!("{0}{0}", &v[i..i + 1]));
            Some(Rgb(d(0)?, d(1)?, d(2)?))
        }
        _ => None,
    }
}

/// Colours read from a file before gaps are filled.
#[derive(Default)]
pub(crate) struct Raw {
    pub(crate) fg: Option<Rgb>,
    pub(crate) bg: Option<Rgb>,
    pub(crate) cursor: Option<Rgb>,
    pub(crate) ansi: [Option<Rgb>; 16],
    pub(crate) indexed: BTreeMap<u8, Rgb>,
    generate: Option<bool>,
    harmonious: Option<bool>,
    pub(crate) unreadable: Vec<String>,
}

impl Raw {
    pub(crate) fn has_colours(&self) -> bool {
        self.fg.is_some()
            || self.bg.is_some()
            || self.cursor.is_some()
            || self.ansi.iter().any(Option::is_some)
            || !self.indexed.is_empty()
            || self.generate == Some(true)
    }

    pub(crate) fn overlay(self, mut theme: Theme) -> Theme {
        theme.foreground = self.fg.unwrap_or(theme.foreground);
        theme.background = self.bg.unwrap_or(theme.background);
        theme.cursor = self.cursor.unwrap_or(theme.foreground);
        for (value, slot) in self.ansi.into_iter().zip(&mut theme.ansi) {
            if let Some(value) = value {
                *slot = value;
            }
        }
        theme.accent = theme.ansi[4];
        theme.palette.indexed.extend(self.indexed);
        if let Some(value) = self.generate {
            theme.palette.generate = value;
        }
        if let Some(value) = self.harmonious {
            theme.palette.harmonious = value;
        }
        theme
    }
}

/// Apply a layer of `name = value` colour configuration.
pub(crate) fn equals_conf(t: &str, r: &mut Raw) {
    for line in t
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim().trim_matches('"'));
        match k {
            "foreground" | "background" | "cursor-color" => {
                let value = if v.is_empty() {
                    None
                } else if let Some(value) = vt::parse_color(v).or_else(|| hex(v)) {
                    Some(value)
                } else {
                    r.unreadable
                        .push(format!("{k}: {v:?} is not an RGB colour"));
                    continue;
                };
                match k {
                    "foreground" => r.fg = value,
                    "background" => r.bg = value,
                    _ => r.cursor = value,
                }
            }
            "palette" if v.is_empty() => {
                r.ansi.fill(None);
                r.indexed.clear();
            }
            "palette" => {
                let entry = vt::parse_palette_entry(v).or_else(|| {
                    let (index, rgb) = v.split_once('=')?;
                    Some((index.trim().parse().ok()?, hex(rgb)?))
                });
                match entry {
                    Some((i @ 0..=15, rgb)) => r.ansi[usize::from(i)] = Some(rgb),
                    Some((i, rgb)) => {
                        r.indexed.insert(i, rgb);
                    }
                    None => r.unreadable.push(format!(
                        "palette: {v:?} must be an index from 0 to 255 and an RGB colour"
                    )),
                }
            }
            "palette-generate" | "palette-harmonious" => {
                let value = match v {
                    "true" => true,
                    "false" | "" => false,
                    _ => {
                        r.unreadable.push(format!("{k}: expected true or false"));
                        continue;
                    }
                };
                if k == "palette-generate" {
                    r.generate = Some(value);
                } else {
                    r.harmonious = Some(value);
                }
            }
            _ => {}
        }
    }
}

/// Terminal-config colour layers from lowest to highest priority.
pub(crate) fn follow_config(base: Theme, config: &str, named: Option<&str>) -> Option<Theme> {
    let mut raw = Raw::default();
    if let Some(named) = named {
        equals_conf(named, &mut raw);
    }
    equals_conf(config, &mut raw);
    raw.has_colours().then(|| raw.overlay(base))
}
