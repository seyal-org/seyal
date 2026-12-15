//! Client side of `bulk.transfer`: input larger than one message goes up in numbered chunks and is
//! then named in the consuming action. A failure part-way cancels the transfer, so the service
//! holds nothing of an abandoned upload (it also drops it when the connection closes).

use serde_json::{Value, json};
use seyal_protocol::{
    ErrorBody,
    limits::{BULK_CHUNK_BYTES, INPUT_MESSAGE_BYTES},
    screen_sync::b64_encode,
};

/// One action call: what [`crate::Calls`] does, as a closure so any caller can supply it.
pub type Call<'a> = &'a mut dyn FnMut(&str, Value) -> Result<Value, ErrorBody>;

/// Uploads `data` as a finished `kind` transfer and returns its id.
pub fn upload(call: Call, kind: &str, data: &[u8]) -> Result<String, ErrorBody> {
    let begun = call(
        "bulk.transfer",
        json!({"op": "begin", "kind": kind, "total": data.len()}),
    )?;
    let id = begun["bulk"]
        .as_str()
        .ok_or_else(|| ErrorBody::new("invalid_params", "bulk.transfer begin named no transfer"))?
        .to_owned();
    let sent = (|| {
        for (seq, chunk) in data.chunks(BULK_CHUNK_BYTES).enumerate() {
            call(
                "bulk.transfer",
                json!({"op": "chunk", "bulk": id, "seq": seq, "data": b64_encode(chunk)}),
            )?;
        }
        call("bulk.transfer", json!({"op": "end", "bulk": id}))
    })();
    if let Err(e) = sent {
        let _ = call("bulk.transfer", json!({"op": "cancel", "bulk": id}));
        return Err(e);
    }
    Ok(id)
}

/// Pastes `text` into `session`: one `session.paste` when it fits a message, otherwise through a
/// bulk transfer. `confirm` is passed on as given.
pub fn paste(call: Call, session: &str, text: &str, confirm: bool) -> Result<Value, ErrorBody> {
    if text.len() <= INPUT_MESSAGE_BYTES {
        let mut p = json!({"session": session, "text": text});
        if confirm {
            p["confirm"] = json!(true);
        }
        return call("session.paste", p);
    }
    let id = upload(call, "paste", text.as_bytes())?;
    let mut p = json!({"session": session, "bulk": id});
    if confirm {
        p["confirm"] = json!(true);
    }
    // The transfer is consumed by the paste, also when the paste asks for confirmation: the
    // caller then repeats the whole paste with `confirm`.
    call("session.paste", p)
}
