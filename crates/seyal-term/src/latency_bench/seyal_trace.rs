//! The Seyal window's own trace (`SEYAL_PERF_TRACE`), reduced to what attribution needs: the
//! launch marks and the key-to-queued-frame delays. The helper never alters the trace.

use std::collections::BTreeMap;

use serde_json::Value;

#[derive(Debug, Default, PartialEq)]
pub(crate) struct TraceSummary {
    /// First occurrence of each event, microseconds since the window's `process_start`.
    pub(crate) marks_us: BTreeMap<String, u64>,
    /// Each `key_to_next_present_queued_us` value, in trace order.
    pub(crate) key_to_present_us: Vec<u64>,
    /// Lines that were not valid trace records (a cut-off last line is tolerated).
    pub(crate) problems: Vec<String>,
}

pub(crate) fn parse(text: &str) -> TraceSummary {
    let mut out = TraceSummary::default();
    let mut lines: Vec<&str> = text.split('\n').collect();
    let complete = lines.last() == Some(&"");
    if complete {
        lines.pop();
    }
    let last = lines.len().saturating_sub(1);
    for (n, line) in lines.iter().enumerate() {
        let record = serde_json::from_str::<Value>(line).ok().and_then(|v| {
            let ev = v.get("ev")?.as_str()?.to_string();
            let t = v.get("t_us")?.as_u64()?;
            Some((ev, t, v))
        });
        let Some((ev, t, v)) = record else {
            if complete || n != last {
                out.problems.push(format!("malformed trace line {}", n + 1));
            }
            continue;
        };
        out.marks_us.entry(ev).or_insert(t);
        if let Some(us) = v
            .get("key_to_next_present_queued_us")
            .and_then(Value::as_u64)
        {
            out.key_to_present_us.push(us);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = r#"{"t_us":0,"ev":"process_start","epoch_ns":5,"pid":1}"#;

    #[test]
    fn collects_first_marks_and_key_delays() {
        let text = format!(
            "{HEAD}\n{}\n{}\n{}\n",
            r#"{"t_us":900,"ev":"first_shell_content"}"#,
            r#"{"t_us":1000,"ev":"present","draw_us":3,"key_to_next_present_queued_us":410}"#,
            r#"{"t_us":2000,"ev":"present","draw_us":3,"key_to_next_present_queued_us":380}"#,
        );
        let t = parse(&text);
        assert_eq!(t.marks_us.get("first_shell_content"), Some(&900));
        assert_eq!(t.marks_us.get("present"), Some(&1000));
        assert_eq!(t.key_to_present_us, vec![410, 380]);
        assert!(t.problems.is_empty());
    }

    #[test]
    fn a_cut_off_last_line_is_tolerated_but_other_damage_is_reported() {
        let cut = format!("{HEAD}\n{{\"t_us\":9,\"ev\":\"pres");
        assert!(parse(&cut).problems.is_empty());
        let bad = format!("{HEAD}\nnot json\n{{\"t_us\":9,\"ev\":\"present\"}}\n");
        assert_eq!(parse(&bad).problems, vec!["malformed trace line 2"]);
        let complete_garbage = format!("{HEAD}\ngarbage\n");
        assert_eq!(parse(&complete_garbage).problems.len(), 1);
    }
}
