//! Tailnet host discovery (REMOTE-022): list peers from `tailscale status --json`. Discovery
//! only reports candidates; it never adds a profile, trusts a host key or installs anything.

use serde_json::{Value, json};

/// A discovered peer. `ssh_ready` is only a hint (online, not this machine): the host key and
/// authentication are still checked by `host.check` on first use.
pub fn parse_tailscale(text: &str) -> Result<Vec<Value>, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("not tailscale JSON: {e}"))?;
    let peers = v
        .get("Peer")
        .and_then(|p| p.as_object())
        .ok_or("no Peer list in tailscale status")?;
    let mut out: Vec<Value> = peers
        .values()
        .take(512)
        .filter_map(|p| {
            let name = p["HostName"].as_str()?;
            // Only plain DNS-label style names become suggested hosts.
            if name.is_empty()
                || name.len() > 253
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
                || name.starts_with('-')
            {
                return None;
            }
            let dns = p["DNSName"].as_str().unwrap_or("").trim_end_matches('.');
            let ips: Vec<&str> = p["TailscaleIPs"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
                .unwrap_or_default();
            let online = p["Online"].as_bool().unwrap_or(false);
            Some(json!({
                "name": name, "dns_name": dns, "addresses": ips, "os": p["OS"],
                "online": online, "ssh_ready": online && !ips.is_empty(),
                "suggest": {"label": name, "host": if dns.is_empty() { name } else { dns }},
            }))
        })
        .collect();
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_peers_and_drops_hostile_names() {
        let t = r#"{"Self":{"HostName":"me"},"Peer":{"a":{"HostName":"nas","DNSName":"nas.tail1.ts.net.","TailscaleIPs":["100.64.0.2"],"Online":true,"OS":"linux"},
          "b":{"HostName":"-oProxyCommand=x","Online":true},"c":{"HostName":"old","Online":false,"TailscaleIPs":["100.64.0.3"]}}}"#;
        let v = parse_tailscale(t).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0]["name"], "nas");
        assert_eq!(v[0]["suggest"]["host"], "nas.tail1.ts.net");
        assert_eq!(v[0]["ssh_ready"], true);
        assert_eq!(v[1]["ssh_ready"], false);
        assert!(parse_tailscale("{}").is_err());
        assert!(parse_tailscale("nope").is_err());
    }
}
