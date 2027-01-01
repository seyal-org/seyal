//! Input filters in front of the engine. Terminal output is untrusted, and the pinned engine
//! mishandles a few inputs; each filter is a small bounded state machine that works across
//! `feed` calls and fails closed. Each names the engine finding it was written for. Engine 1.1
//! fixes some of those itself; the filters stay as a second line, checked against its input table.

/// U+FE0E (VARIATION SELECTOR-15, the text-presentation selector) in UTF-8.
const VS15: [u8; 3] = [0xEF, 0xB8, 0x8E];

use super::IMAGE_STORAGE;
use crate::engine::api::MAX_CLIPBOARD_BYTES;

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
/// CAN and SUB end any control string.
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;

/// Most bytes of an open OSC 66, 72, 99, 7501 or 7503 the engine may hold (ENG-06).
const OSC_CAP: usize = 64 * 1024;
/// Most bytes of an open OSC 52: base64 of the largest clipboard write Seyal accepts, plus room
/// for the target field.
const OSC52_CAP: usize = MAX_CLIPBOARD_BYTES / 3 * 4 + 4 + 4096;

#[derive(Default)]
pub(super) struct Guard {
    vs15: Vs15,
    seq: Seq,
    mid: Vec<u8>,
    out: Vec<u8>,
}

impl Guard {
    /// What the engine may be given for `input`, on a grid of `geometry`. Returns `input` itself
    /// when nothing changes.
    pub(super) fn filter<'a>(&'a mut self, input: &'a [u8], geometry: Geometry) -> &'a [u8] {
        let Self {
            vs15,
            seq,
            mid,
            out,
        } = self;
        let input = vs15.run(input, mid);
        seq.run(input, geometry, out)
    }
}

/// The grid the engine draws on: what a placement may be sized against.
#[derive(Clone, Copy)]
pub(super) struct Geometry {
    pub(super) cols: u16,
    pub(super) rows: u16,
    /// Pixels in a cell; 0 while the window has not said.
    pub(super) cell: (u32, u32),
}

/// Most bytes of the control data of a graphics command that is looked at; a longer one is
/// dropped whole. The real keys fit in well under a hundred.
const HEADER_MAX: usize = 512;

/// How far an open escape sequence has got.
#[derive(Default)]
enum State {
    #[default]
    Ground,
    /// An ESC was read and has gone on: the engine is in its escape state, and the next byte says
    /// what it starts.
    Esc,
    /// Inside a CSI, a DCS or an escape sequence with intermediates: not a string the guard
    /// limits, but a state in which the engine reads a raw C1 opener as the start of a string.
    Plain(Plain),
    /// Inside an OSC.
    Osc(Osc),
    /// Past the cap of an OSC: bytes are dropped up to the real terminator.
    OscDiscard,
    /// ESC and the introducer of an APC, SOS or PM string (`_`, `X`, `^`) were read and are held
    /// back: a graphics command starts with `G`.
    ApcIntro(u8),
    /// The introducer and control data of a graphics command, held back until it is complete.
    ApcHeader(u8, Vec<u8>),
    /// The rest of an APC; `drop`: the engine is not given it.
    ApcPayload(Payload),
}

/// The sequences the guard follows only to keep a C1 opener out of them.
#[derive(Clone, Copy, PartialEq)]
enum Plain {
    /// `ESC [`: parameters, then a final byte 0x40-0x7E.
    Csi,
    /// `ESC P`: passthrough up to ST (ESC, CAN or SUB end it here).
    Dcs,
    /// `ESC` and intermediate bytes 0x20-0x2F: a final byte 0x30-0x7E ends it.
    Inter,
}

impl Plain {
    fn ends_with(self, b: u8) -> bool {
        match self {
            Self::Csi => (0x40..=0x7e).contains(&b),
            Self::Dcs => false,
            Self::Inter => (0x30..=0x7e).contains(&b),
        }
    }
}

/// The payload of a graphics command on its way through.
#[derive(Default)]
struct Payload {
    /// The engine is not given it.
    drop: bool,
    /// Its size counts towards a chunked transfer.
    track: bool,
    /// Base64 bytes seen.
    bytes: u64,
    /// The load as it was before this command: what it is again if the command is cancelled.
    before: Option<Transfer>,
}

/// A chunked image load the engine has started (`m=1`).
#[derive(Clone, Copy)]
struct Transfer {
    /// Decoded bytes of the chunks the engine has been given.
    bytes: u64,
    /// The rest of the load is refused.
    dropping: bool,
    /// The engine holds part of it.
    forwarded: bool,
}

/// Ends a load the engine holds part of: an empty final chunk, with replies off. It cannot
/// complete (the size is wrong), so the engine throws what it held away.
const CANCEL: &[u8] = b"\x1b_Ga=t,q=2,m=0;\x1b\\";

struct Osc {
    number: u32,
    /// Still reading the command number.
    in_number: bool,
    /// Most bytes the engine may be given of this OSC; 0 for no cap.
    cap: usize,
    /// Bytes given so far.
    len: usize,
}

/// ENG-06: the engine buffers the whole of an OSC 52, 66, 72, 99, 7501 or 7503 until a terminator
/// arrives, up to 8 MiB each, far past what Seyal uses of any of them. Past the cap the sequence is
/// ended with ST (the engine dispatches what it has, which it refuses or truncates) and bytes are
/// dropped until the real terminator. ESC, BEL, CAN and SUB end an OSC; a terminator the engine
/// does not honour only costs the dropped bytes.
#[derive(Default)]
struct Seq {
    state: State,
    transfer: Option<Transfer>,
}

fn is_end(b: u8) -> bool {
    matches!(b, BEL | ESC | CAN | SUB)
}

/// The raw C1 bytes that open a string (OSC 0x9D; APC 0x9F, SOS 0x98, PM 0x9E). The engine reads
/// them as an opener in every state but the ground, where it decodes UTF-8 and a lone one is
/// invalid; so they are removed wherever the guard is past an ESC, where no valid text is.
fn is_c1_opener(b: u8) -> bool {
    matches!(b, 0x98 | 0x9d | 0x9e | 0x9f)
}

/// The C0 controls the engine ignores inside an OSC string: its OSC parser never sees them.
fn ignored_in_osc(b: u8) -> bool {
    matches!(b, 0x00..=0x06 | 0x08..=0x17 | 0x19 | 0x1c..=0x1f)
}

/// The C0 controls the engine executes without leaving its escape state.
fn runs_in_escape(b: u8) -> bool {
    matches!(b, 0x00..=0x17 | 0x19 | 0x1c..=0x1f)
}

/// Where the engine is after `b`, read in one of the sequences the guard follows: a C1 byte from
/// 0x90 or 0x9B starts a DCS or a CSI; the other C1 controls, CAN, SUB and a final byte return it
/// to the ground.
fn after_c1(b: u8) -> State {
    match b {
        0x90 => State::Plain(Plain::Dcs),
        0x9b => State::Plain(Plain::Csi),
        _ => State::Ground,
    }
}

fn is_apc_end(b: u8) -> bool {
    matches!(b, ESC | CAN | SUB)
}

/// ENG-03: the engine moves the cursor down once for every row a placement covers, and works
/// that out from `r` and `c` (cells), `w` and `h` (the source rectangle, pixels) and `X` and
/// `Y` (offsets inside the first cell) with unchecked 32-bit arithmetic: `r=4294967295` keeps the
/// engine thread busy for billions of steps. Each key is cut down to what the grid can show; a
/// value within the limit is kept as written. Other keys are copied untouched. What the engine
/// derives from the image's own size, when only one of `r` and `c` is given, is not bounded
/// here.
fn clamp_placement(header: &[u8], geometry: Geometry, out: &mut Vec<u8>) -> Option<Keys> {
    let (cols, rows) = (u64::from(geometry.cols), u64::from(geometry.rows));
    let (cw, ch) = (u64::from(geometry.cell.0), u64::from(geometry.cell.1));
    let source = |cell: u64, cells: u64| if cell > 0 { cells * cell } else { 1 << 24 };
    let offset = |cell: u64| if cell > 0 { cell } else { 1 << 16 };
    let mut keys = Keys::default();
    for (n, pair) in header.split(|&b| b == b',').enumerate() {
        if header.is_empty() {
            break;
        }
        if !well_formed(pair) {
            return None;
        }
        if n > 0 {
            out.push(b',');
        }
        if let [key, b'=', value @ ..] = pair {
            let value = number(value);
            match key {
                b'a' => keys.action = value.map_or(0, |a| a as u8),
                b'm' => keys.more = value.is_some_and(|m| m > 0),
                b'f' => keys.format = value,
                b's' => keys.width = value.unwrap_or(0),
                b'v' => keys.height = value.unwrap_or(0),
                b't' => keys.medium = value.map_or(0, |t| t as u8),
                _ => {}
            }
        }
        let limit = match pair {
            [b'c', b'=', ..] => cols,
            [b'r', b'=', ..] => rows,
            [b'w', b'=', ..] => source(cw, cols),
            [b'h', b'=', ..] => source(ch, rows),
            [b'X', b'=', ..] => offset(cw),
            [b'Y', b'=', ..] => offset(ch),
            _ => u64::MAX,
        };
        match pair.get(2..).and_then(number) {
            Some(value) if value > limit => {
                out.extend_from_slice(&pair[..2]);
                out.extend_from_slice(limit.to_string().as_bytes());
            }
            _ => out.extend_from_slice(pair),
        }
    }
    if keys.medium != b'd' {
        keys.more = false;
    }
    Some(keys)
}

/// `k=v` with a letter for `k` and for `v` digits, one printable character, or (for the signed
/// keys) a minus sign and digits: the only forms the engine's own reader accepts. It reads
/// anything else as a malformed command; one with a stray non-ASCII byte in a value was seen to
/// make it spin and then overflow, so such a command is not passed on.
fn well_formed(pair: &[u8]) -> bool {
    let [key, b'=', value @ ..] = pair else {
        return false;
    };
    let digits = |v: &[u8]| !v.is_empty() && v.iter().all(u8::is_ascii_digit);
    key.is_ascii_alphabetic()
        && (digits(value)
            || matches!(value, [c] if (0x21..=0x7e).contains(c))
            || (matches!(key, b'z' | b'H' | b'V')
                && value.first() == Some(&b'-')
                && digits(&value[1..])))
}

/// What a graphics command says about its load.
struct Keys {
    /// `a`: the action, `t` (transmit) when absent.
    action: u8,
    /// `m`: more chunks follow (direct medium only).
    more: bool,
    /// `f`: the pixel format, 32 when absent.
    format: Option<u64>,
    /// `s` and `v`: the pixel size the data claims.
    width: u64,
    height: u64,
    /// `t`: the medium, direct (`d`) when absent.
    medium: u8,
}

impl Default for Keys {
    fn default() -> Self {
        Self {
            action: b't',
            more: false,
            format: None,
            width: 0,
            height: 0,
            medium: b'd',
        }
    }
}

impl Keys {
    /// The raw pixels it claims would not fit the image storage: the engine would hold up to
    /// 400 MB for such a load while it unpacks it, outside that limit.
    fn too_big(&self) -> bool {
        let bytes_per_pixel = match self.format.unwrap_or(32) {
            24 => 3,
            32 => 4,
            _ => return false,
        };
        self.medium == b'd'
            && self
                .width
                .saturating_mul(self.height)
                .saturating_mul(bytes_per_pixel)
                > IMAGE_STORAGE
    }
}

/// A graphics key's value as the engine reads it: digits, or one other character standing for
/// its code. Saturates; `None` for anything else.
fn number(value: &[u8]) -> Option<u64> {
    match value {
        [] => None,
        [b] if !b.is_ascii_digit() => Some(u64::from(*b)),
        _ if value.iter().all(u8::is_ascii_digit) => Some(value.iter().fold(0u64, |n, d| {
            n.saturating_mul(10).saturating_add(u64::from(d - b'0'))
        })),
        _ => None,
    }
}

fn cap_for(number: u32) -> usize {
    match number {
        52 => OSC52_CAP,
        66 | 72 | 99 | 7501 | 7503 => OSC_CAP,
        _ => 0,
    }
}

/// OSC 5522, the newer clipboard protocol. The engine would answer its reads and carry out its
/// writes; Seyal offers the clipboard through OSC 52 only, so its body never reaches the engine
/// (which ignores the bare number) and a program that asks gets no answer.
fn is_refused(number: u32) -> bool {
    number == 5522
}

impl Seq {
    fn run<'a>(&mut self, input: &'a [u8], geometry: Geometry, out: &'a mut Vec<u8>) -> &'a [u8] {
        if matches!(self.state, State::Ground) && !input.contains(&ESC) {
            return input;
        }
        out.clear();
        let mut i = 0;
        while i < input.len() {
            match &mut self.state {
                State::Ground => match input[i..].iter().position(|&b| b == ESC) {
                    None => {
                        out.extend_from_slice(&input[i..]);
                        break;
                    }
                    Some(at) => {
                        out.extend_from_slice(&input[i..i + at]);
                        i += at + 1;
                        out.push(ESC);
                        self.state = State::Esc;
                    }
                },
                State::Esc => match input[i] {
                    // The ESC has gone on, so the engine is in its escape state: it runs these
                    // and stays (`ESC NUL ]` is still an OSC), and ignores DEL and the bytes
                    // from 0xA0.
                    b if runs_in_escape(b) || b == 0x7f || b >= 0xa0 => {
                        i += 1;
                        out.push(b);
                    }
                    b if is_c1_opener(b) => i += 1,
                    b @ 0x80..=0x9f => {
                        // From any state the engine goes to a DCS (0x90) or a CSI (0x9b), or
                        // runs the control and returns to the ground.
                        i += 1;
                        out.push(b);
                        self.state = after_c1(b);
                    }
                    intro @ (b'_' | b'X' | b'^') => {
                        i += 1;
                        self.state = State::ApcIntro(intro);
                    }
                    b']' => {
                        i += 1;
                        out.push(b']');
                        self.state = State::Osc(Osc {
                            number: 0,
                            in_number: true,
                            cap: 0,
                            len: 0,
                        });
                    }
                    b @ (b'[' | b'P' | 0x20..=0x2f) => {
                        i += 1;
                        out.push(b);
                        self.state = State::Plain(match b {
                            b'[' => Plain::Csi,
                            b'P' => Plain::Dcs,
                            _ => Plain::Inter,
                        });
                    }
                    _ => {
                        // A final byte, CAN, SUB or another ESC: the engine dispatches or
                        // restarts, so this byte is read from the ground.
                        self.state = State::Ground;
                    }
                },
                State::Plain(kind) => {
                    let kind = *kind;
                    let rest = &input[i..];
                    let n = rest
                        .iter()
                        .position(|&b| {
                            matches!(b, ESC | CAN | SUB | 0x80..=0x9f) || kind.ends_with(b)
                        })
                        .unwrap_or(rest.len());
                    out.extend_from_slice(&rest[..n]);
                    i += n;
                    if let Some(&b) = input.get(i) {
                        i += 1;
                        if b == ESC {
                            out.push(ESC);
                            self.state = State::Esc;
                        } else if !is_c1_opener(b) {
                            out.push(b);
                            self.state = after_c1(b);
                        }
                    }
                }
                State::ApcIntro(intro) => {
                    if input[i] == b'G' {
                        i += 1;
                        self.state = State::ApcHeader(*intro, Vec::new());
                    } else {
                        // Not a graphics command: nothing in Seyal uses another string, and the
                        // engine would still read a `G` after non-ASCII bytes as one. The
                        // introducer still goes on, so the engine sees the string, and what ends
                        // it, as it was sent (it may have been ending an OSC).
                        out.push(*intro);
                        self.state = State::ApcPayload(Payload {
                            drop: true,
                            before: self.transfer,
                            ..Payload::default()
                        });
                    }
                }
                State::ApcHeader(intro, header) => {
                    let rest = &input[i..];
                    let n = rest
                        .iter()
                        .position(|&b| b == b';' || is_apc_end(b))
                        .unwrap_or(rest.len());
                    if header.len() + n > HEADER_MAX {
                        // Not a command anyone sends: nothing of it reaches the engine.
                        out.push(*intro);
                        self.state = State::ApcPayload(Payload {
                            drop: true,
                            before: self.transfer,
                            ..Payload::default()
                        });
                        continue;
                    }
                    header.extend_from_slice(&rest[..n]);
                    i += n;
                    if let Some(&end) = input.get(i) {
                        i += 1;
                        let header = std::mem::take(header);
                        let intro = *intro;
                        if end == CAN || end == SUB {
                            // The engine throws a cancelled command away, and so does the guard:
                            // it neither starts nor ends a load.
                            out.extend_from_slice(&[intro, end]);
                            self.state = State::Ground;
                            continue;
                        }
                        let payload =
                            self.start_command(intro, &header, end == b';', geometry, out);
                        self.state = if end == b';' {
                            State::ApcPayload(payload)
                        } else {
                            Self::after_apc_end(end, out)
                        };
                    }
                }
                State::ApcPayload(payload) => {
                    let rest = &input[i..];
                    let n = rest
                        .iter()
                        .position(|&b| is_apc_end(b))
                        .unwrap_or(rest.len());
                    if !payload.drop {
                        // Base64 is ASCII: a byte with the high bit set is not payload, and one
                        // in the C1 range could open another string in the engine.
                        out.extend(rest[..n].iter().copied().filter(u8::is_ascii));
                    }
                    payload.bytes += n as u64;
                    i += n;
                    if let Some(&end) = input.get(i) {
                        i += 1;
                        if end == CAN || end == SUB {
                            // Cancelled: the engine keeps none of this command's bytes.
                            self.transfer = payload.before;
                        } else if let (true, Some(transfer)) =
                            (payload.track, self.transfer.as_mut())
                        {
                            transfer.bytes += payload.bytes / 4 * 3;
                        }
                        self.state = Self::after_apc_end(end, out);
                    }
                }
                State::Osc(osc) if osc.in_number => {
                    let b = input[i];
                    if b.is_ascii_digit() {
                        osc.number = (osc.number * 10 + u32::from(b - b'0')).min(99_999);
                        out.push(b);
                        i += 1;
                    } else if ignored_in_osc(b) {
                        // The engine drops these before its OSC parser sees them, so they
                        // neither end the number nor count in it.
                        out.push(b);
                        i += 1;
                    } else if b == b';' && is_refused(osc.number) {
                        out.extend_from_slice(&[ESC, b'\\']);
                        self.state = State::OscDiscard;
                    } else {
                        osc.in_number = false;
                        osc.cap = if b == b';' { cap_for(osc.number) } else { 0 };
                    }
                }
                State::Osc(osc) => {
                    let rest = &input[i..];
                    let n = rest.iter().position(|&b| is_end(b)).unwrap_or(rest.len());
                    let room = if osc.cap == 0 {
                        usize::MAX
                    } else {
                        osc.cap.saturating_sub(osc.len)
                    };
                    if n > room {
                        out.extend_from_slice(&rest[..room]);
                        out.extend_from_slice(&[ESC, b'\\']);
                        i += room;
                        self.state = State::OscDiscard;
                        continue;
                    }
                    out.extend_from_slice(&rest[..n]);
                    osc.len += n;
                    i += n;
                    if let Some(&end) = input.get(i) {
                        i += 1;
                        self.state = Self::after_end(end, out, true);
                    }
                }
                State::OscDiscard => {
                    let rest = &input[i..];
                    let n = rest.iter().position(|&b| is_end(b)).unwrap_or(rest.len());
                    i += n;
                    if let Some(&end) = input.get(i) {
                        i += 1;
                        // The engine already left the string: BEL has nothing to end.
                        self.state = Self::after_end(end, out, false);
                    }
                }
            }
        }
        // Nothing was removed or moved: hand back the input itself.
        if out.as_slice() == input { input } else { out }
    }

    fn after_apc_end(end: u8, out: &mut Vec<u8>) -> State {
        if end == ESC {
            out.push(ESC);
            State::Esc
        } else {
            out.push(end);
            State::Ground
        }
    }

    /// Writes the start of a graphics command to `out` with its placement geometry limited to
    /// the grid, unless the command belongs to a load that is refused (VTX-02).
    fn start_command(
        &mut self,
        intro: u8,
        header: &[u8],
        follows: bool,
        geometry: Geometry,
        out: &mut Vec<u8>,
    ) -> Payload {
        let mut shown = Vec::with_capacity(header.len());
        let mut payload = Payload {
            before: self.transfer,
            ..Payload::default()
        };
        let Some(keys) = clamp_placement(header, geometry, &mut shown) else {
            // Malformed: refused whole, and so is the rest of a load it may belong to.
            if let Some(transfer) = self.transfer.as_mut() {
                transfer.dropping = true;
            }
            payload.drop = true;
            out.push(intro);
            return payload;
        };
        if matches!(keys.action, b'f' | b'a' | b'c') {
            // Animation: frames are held outside a single image's size limit and only play when
            // the host drives them, which Seyal does not. The first frame, sent as an ordinary
            // image, still shows.
            payload.drop = true;
        }
        if keys.action == b'd' {
            // Every delete abandons an open load in the engine.
            if self.transfer.is_some_and(|t| !t.dropping) {
                self.transfer = None;
            }
        }
        if matches!(keys.action, b't' | b'T') {
            // While a load is open every transmit command continues it, as in the engine.
            let mut transfer = self.transfer.take().unwrap_or(Transfer {
                bytes: 0,
                dropping: false,
                forwarded: false,
            });
            // Looked at on every chunk: whether the engine still has the load open is not always
            // known here, and what it would take for a new one must fit as well.
            transfer.dropping |= keys.too_big() || transfer.bytes >= IMAGE_STORAGE;
            if transfer.dropping && transfer.forwarded {
                // The cancel ends in ST, which leaves the string the ESC already sent began:
                // this command starts again from an ESC of its own.
                out.extend_from_slice(CANCEL);
                out.push(ESC);
                transfer.forwarded = false;
                // The load is gone from the engine even if this command is cancelled later.
                payload.before = Some(transfer);
            }
            payload.drop = transfer.dropping;
            if keys.more && !payload.drop {
                transfer.forwarded = true;
                payload.track = true;
            }
            if keys.more {
                self.transfer = Some(transfer);
            }
        }
        if payload.drop {
            out.push(intro);
        } else {
            out.extend_from_slice(&[intro, b'G']);
            out.extend_from_slice(&shown);
            if follows {
                out.push(b';');
            }
        }
        payload
    }

    /// The state after a byte that ends a control string. `forward`: the engine is still in the
    /// string, so the byte must reach it.
    fn after_end(end: u8, out: &mut Vec<u8>, forward: bool) -> State {
        match end {
            ESC => {
                out.push(ESC);
                State::Esc
            }
            BEL if !forward => State::Ground,
            _ => {
                out.push(end);
                State::Ground
            }
        }
    }
}

/// ENG-01: U+FE0E after a wide character at the right margin underflows a column count in the
/// engine (out-of-bounds write when built without safety checks, abort otherwise). Seyal turns
/// grapheme clustering (mode 2027) on for every pane, so the selector is removed from the
/// stream. Visible effect: a symbol that has both forms is always drawn as the engine draws it
/// by default. Up to two bytes of a split selector are held back until the next call.
#[derive(Default)]
struct Vs15 {
    held: usize,
}

impl Vs15 {
    fn run<'a>(&mut self, input: &'a [u8], mid: &'a mut Vec<u8>) -> &'a [u8] {
        if self.held == 0 && !input.contains(&VS15[0]) {
            return input;
        }
        mid.clear();
        let mut rest = input;
        while let Some((&b, tail)) = rest.split_first() {
            if self.held == 0 {
                match rest.iter().position(|&x| x == VS15[0]) {
                    None => {
                        mid.extend_from_slice(rest);
                        break;
                    }
                    Some(at) => {
                        mid.extend_from_slice(&rest[..at]);
                        self.held = 1;
                        rest = &rest[at + 1..];
                        continue;
                    }
                }
            }
            rest = tail;
            if b == VS15[self.held] {
                self.held += 1;
                if self.held == VS15.len() {
                    self.held = 0;
                }
                continue;
            }
            // Not the selector after all: give back what was held, then look at `b` afresh.
            mid.extend_from_slice(&VS15[..self.held]);
            self.held = 0;
            if b == VS15[0] {
                self.held = 1;
            } else {
                mid.push(b);
            }
        }
        mid
    }
}

#[cfg(test)]
#[path = "guard_tests.rs"]
mod tests;
