//! A metadata-only write can carry forward text that is already durable for the same receipt.

use serde_json::Value;

pub(super) fn preserve(previous: &Value, current: &mut Value) {
    if ["id", "created_ms", "kind"]
        .into_iter()
        .any(|key| previous[key] != current[key])
    {
        return;
    }
    if current["summary"] == "" && previous["summary"].is_string() {
        current["summary"] = previous["summary"].clone();
    }
    if ["child_session", "run_id", "submission"]
        .into_iter()
        .any(|key| previous[key] != current[key])
    {
        return;
    }
    for key in ["result", "inferred"] {
        let old = &previous[key];
        let new = &current[key];
        if new["text"].is_null()
            && old["text"].is_string()
            && old["at_ms"].is_u64()
            && old["at_ms"] == new["at_ms"]
            && old["source"] == new["source"]
        {
            current[key]["text"] = old["text"].clone();
        }
    }
}

pub(super) fn previous_row(bytes: &[u8], id: &str) -> Option<Value> {
    let complete = bytes.iter().rposition(|byte| *byte == b'\n')?;
    bytes[..complete].rsplit(|byte| *byte == b'\n').find_map(|line| {
        let row = serde_json::from_slice::<Value>(line).ok()?;
        (row["id"] == id).then_some(row)
    })
}
