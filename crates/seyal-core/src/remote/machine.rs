//! When two spellings are one machine: what protection and grants go by. Picking a saved host is
//! stricter and lives with the picker.

use crate::remote::profile::Profile;

/// Whether `p` may be what `host` means: what protects, and what a grant reaches. Letter case,
/// the root dot and the way an address is written do not make another machine.
pub(crate) fn names(p: &Profile, host: &str) -> bool {
    let asked = machine(host);
    p.ssh_alias
        .as_deref()
        .is_some_and(|alias| machine(alias) == asked)
        || machine(&p.host) == asked
}

/// One way of writing each machine: an address in its usual form (IPv6 with its zone, and an
/// IPv4 address in any form `inet_aton` takes, which ssh does), else the name in lower case
/// without the root dot.
fn machine(name: &str) -> String {
    let name = name.trim_end_matches('.');
    let bare = name
        .strip_prefix('[')
        .and_then(|n| n.strip_suffix(']'))
        .unwrap_or(name);
    let (address, zone) = bare
        .split_once('%')
        .map_or((bare, None), |(a, z)| (a, Some(z)));
    if let Ok(v6) = address.parse::<std::net::Ipv6Addr>() {
        return match (zone, v6.to_ipv4_mapped()) {
            (None, Some(v4)) => v4.to_string(),
            (None, None) => v6.to_string(),
            (Some(zone), _) => format!("{v6}%{zone}"),
        };
    }
    inet_aton(bare).map_or_else(|| name.to_lowercase(), |v4| v4.to_string())
}

/// An IPv4 address as the C library reads it: one to four parts, each decimal, octal (`0…`) or
/// hexadecimal (`0x…`), the last filling the bytes that remain.
fn inet_aton(text: &str) -> Option<std::net::Ipv4Addr> {
    let number = |part: &str| {
        let (digits, radix) = match part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
            Some(hex) => (hex, 16),
            None if part.len() > 1 && part.starts_with('0') => (&part[1..], 8),
            None => (part, 10),
        };
        let all_digits = !digits.is_empty() && digits.chars().all(|c| c.is_digit(radix));
        all_digits
            .then(|| u32::from_str_radix(digits, radix).ok())
            .flatten()
    };
    let parts: Vec<u32> = text.split('.').map(number).collect::<Option<_>>()?;
    let (&last, first) = parts.split_last()?;
    if first.len() > 3 || first.iter().any(|&p| p > 255) {
        return None;
    }
    let remaining = 32 - 8 * u32::try_from(first.len()).ok()?;
    if u64::from(last) >= 1 << remaining {
        return None;
    }
    let high = first
        .iter()
        .enumerate()
        .fold(0u32, |all, (i, &p)| all | p << (24 - 8 * i));
    Some(std::net::Ipv4Addr::from(high | last))
}
