//! Deterministic fuzz harness shared by the `fuzz_*` test binaries (F17). No dependency: a seeded
//! xorshift generator, a bounded case loop, a replayable corpus and a failure report that says
//! how to reproduce the case with one command. See `docs/fuzzing.md`.
//!
//! Environment (all optional):
//! - `FUZZ_SEED`  start seed (decimal or `0x` hex); default is a fixed constant, so a plain
//!   `make test` runs the same cases every time.
//! - `FUZZ_SCALE` multiplies every target's small per-commit case count (`make fuzz` uses 40).
//! - `FUZZ_ITERS` cases per target, absolute (overrides the above; for replaying one target).
//! - `FUZZ_CASE`  run exactly one case, by the case seed a failure printed.
//! - `FUZZ_SAVE`  directory for the input of a failing case (default: the cargo target tmp dir).
//! - `FUZZ_TRACE` file prefix; `<prefix>.<target>` always names the case being run, for faults that abort the process
//!   (a panic of the safety-checked engine): replay it with `FUZZ_CASE`.
#![allow(dead_code, reason = "each fuzz binary uses a subset of the helpers")]

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
};

pub const DEFAULT_SEED: u64 = 0x5eed_f170_0000_0001;

/// The generator: xorshift64* over a splitmix64-scrambled seed. Same seed, same stream, on every
/// platform.
pub struct Rng(u64);

fn splitmix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(splitmix(seed) | 1)
    }
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    /// Uniform in `0..n` (`n == 0` gives 0).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
    pub fn range(&mut self, lo: usize, hi_incl: usize) -> usize {
        lo + self.below(hi_incl - lo + 1)
    }
    /// True with probability `num / den`.
    pub fn chance(&mut self, num: usize, den: usize) -> bool {
        self.below(den) < num
    }
    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
    /// Random bytes, 0 to `max` of them.
    pub fn bytes_upto(&mut self, max: usize) -> Vec<u8> {
        let n = self.below(max + 1);
        self.bytes(n)
    }
    /// A string of `n` characters drawn from `alphabet`.
    pub fn string_from(&mut self, alphabet: &[char], n: usize) -> String {
        (0..n).map(|_| *self.pick(alphabet)).collect()
    }
    /// A string of 0 to `max` characters drawn from `alphabet`.
    pub fn string_upto(&mut self, alphabet: &[char], max: usize) -> String {
        let n = self.below(max + 1);
        self.string_from(alphabet, n)
    }
    /// A length that favours the boundaries: mostly small, sometimes at or around a limit.
    pub fn size(&mut self, limits: &[usize]) -> usize {
        match self.below(10) {
            0..=5 => self.below(64),
            6..=7 => self.below(4096),
            _ => {
                let l = *self.pick(limits);
                (l + self.below(3)).saturating_sub(1)
            }
        }
    }
}

/// One generated case: its own generator and the input to save if it fails.
pub struct Case {
    pub rng: Rng,
    pub seed: u64,
    pub index: u64,
    input: Vec<u8>,
}

impl Case {
    /// Remembers the case's input; a failing case saves it as a regression fixture.
    pub fn record(&mut self, bytes: &[u8]) {
        self.input.clear();
        self.input
            .extend_from_slice(&bytes[..bytes.len().min(1 << 20)]);
    }
}

fn parse_u64(s: &str) -> Option<u64> {
    let s = s.trim().replace('_', "");
    match s.strip_prefix("0x") {
        Some(h) => u64::from_str_radix(h, 16).ok(),
        None => s.parse().ok(),
    }
}

fn env_u64(name: &str) -> Option<u64> {
    let v = std::env::var(name).ok()?;
    Some(parse_u64(&v).unwrap_or_else(|| panic!("{name}={v:?} is not a number")))
}

/// Runs `body` for `default_iters` cases (or `FUZZ_ITERS`), each from its own seed. A panic is
/// caught, the input saved, and re-raised with the seed and the replay command.
pub fn run(target: &str, default_iters: u64, mut body: impl FnMut(&mut Case)) {
    let seed = env_u64("FUZZ_SEED").unwrap_or(DEFAULT_SEED);
    let iters = env_u64("FUZZ_ITERS")
        .unwrap_or(default_iters.saturating_mul(env_u64("FUZZ_SCALE").unwrap_or(1)));
    let one = env_u64("FUZZ_CASE");
    // Visible in the log of every run (cargo shows it for a failing test, `make fuzz` for all).
    println!(
        "fuzz {target}: seed={seed:#x} iters={}",
        if one.is_some() { 1 } else { iters }
    );
    let cases: Vec<(u64, u64)> = match one {
        Some(c) => vec![(0, c)],
        None => (0..iters)
            .map(|i| (i, splitmix(seed ^ i.wrapping_mul(0x9e37_79b9_7f4a_7c15))))
            .collect(),
    };
    for (index, case_seed) in cases {
        let mut case = Case {
            rng: Rng::new(case_seed),
            seed: case_seed,
            index,
            input: Vec::new(),
        };
        // A fault inside a safety-checked engine aborts the process, which no handler can
        // catch: with `FUZZ_TRACE=<prefix>` the case about to run is already written to `<prefix>.<target>`.
        if let Some(mut file) = std::env::var_os("FUZZ_TRACE") {
            file.push(format!(".{target}"));
            let line = format!("target={target} iter={index} case={case_seed:#x}\n");
            let _ = std::fs::write(file, line);
        }
        if let Err(p) = catch_unwind(AssertUnwindSafe(|| body(&mut case))) {
            let why = p
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                .unwrap_or_else(|| "non-string panic".into());
            let saved = save(target, &case);
            // The test binary is `<name>-<hash>`; the replay command names the test, not the hash.
            let bin = std::env::current_exe()
                .ok()
                .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
                .map(|s| s.rsplit_once('-').map_or(s.clone(), |(a, _)| a.to_owned()))
                .unwrap_or_else(|| "fuzz_<name>".into());
            panic!(
                "FUZZ FAILURE target={target} seed={seed:#x} iter={index} case={case_seed:#x}\n\
                 saved input: {saved}\n\
                 replay: FUZZ_CASE={case_seed:#x} cargo test --release --locked -p seyal-core \
                 --test {bin} -- --nocapture\n\
                 to keep it: copy the saved input to crates/seyal-core/tests/fixtures/fuzz/{target}/\n\
                 cause: {why}",
            );
        }
    }
}

fn save(target: &str, case: &Case) -> String {
    if case.input.is_empty() {
        return "(the target recorded no input)".into();
    }
    let dir = std::env::var_os("FUZZ_SAVE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("fuzz-failures"));
    let file = dir.join(format!("{target}-{:016x}.bin", case.seed));
    match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, &case.input)) {
        Ok(()) => file.display().to_string(),
        Err(e) => format!("(could not save: {e})"),
    }
}

/// The checked-in regression inputs of `target`: `tests/fixtures/fuzz/<target>/*`, in name order.
/// Every fuzz target replays them through the same check as a generated case.
pub fn corpus(target: &str) -> Vec<(String, Vec<u8>)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/fuzz")
        .join(target);
    let mut files: Vec<_> = match std::fs::read_dir(&dir) {
        Ok(d) => d.filter_map(Result::ok).map(|e| e.path()).collect(),
        Err(_) => return vec![],
    };
    files.sort();
    files
        .into_iter()
        .filter(|p| p.is_file())
        .filter_map(|p| {
            let name = p.file_name()?.to_string_lossy().into_owned();
            Some((name, std::fs::read(&p).ok()?))
        })
        .collect()
}

/// Mutates `data` in place: flips, overwrites, inserts, deletes and truncates, a few at a time.
pub fn mutate(rng: &mut Rng, data: &mut Vec<u8>) {
    for _ in 0..1 + rng.below(4) {
        let n = data.len();
        match rng.below(6) {
            0 if n > 0 => data[rng.below(n)] ^= 1 << rng.below(8),
            1 if n > 0 => data[rng.below(n)] = rng.next() as u8,
            2 => data.insert(rng.below(n + 1), rng.next() as u8),
            3 if n > 0 => {
                data.remove(rng.below(n));
            }
            4 if n > 0 => data.truncate(rng.below(n)),
            _ => {
                let at = rng.below(n + 1);
                let chunk = rng.bytes_upto(15);
                data.splice(at..at, chunk);
            }
        }
    }
}

/// Current resident set of this process, in bytes (0 when `ps` is unavailable).
pub fn rss_bytes() -> u64 {
    std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim()
                .parse::<u64>()
                .ok()
        })
        .map_or(0, |kb| kb * 1024)
}

// ---- JSON values ------------------------------------------------------------------------------

const WORDS: &[&str] = &[
    "core.info",
    "events.poll",
    "session.create",
    "",
    "a\u{0}b",
    "\u{65e5}\u{672c}",
    "\u{1f600}",
    "..",
    "x",
];

pub fn rand_string(rng: &mut Rng) -> String {
    match rng.below(4) {
        0 => (*rng.pick(WORDS)).to_owned(),
        1 => rng.string_upto(
            &['a', 'b', 'Z', '0', '"', '\\', '\n', '\u{e9}', '\u{1f4a9}'],
            23,
        ),
        2 => String::from_utf8_lossy(&rng.bytes_upto(23)).into_owned(),
        _ => "k".repeat(rng.below(300)),
    }
}

/// A random JSON value, at most `depth` containers deep.
pub fn rand_value(rng: &mut Rng, depth: usize) -> serde_json::Value {
    use serde_json::{Map, Value, json};
    match rng.below(if depth == 0 { 6 } else { 9 }) {
        0 => Value::Null,
        1 => Value::Bool(rng.chance(1, 2)),
        2 => json!(rng.next()),
        3 => json!(rng.next() as i64),
        4 => json!(f64::from_bits(rng.next()) * 1e-3)
            .as_f64()
            .filter(|f| f.is_finite())
            .map_or(json!(1.5), |f| json!(f)),
        5 => Value::String(rand_string(rng)),
        6 | 7 => Value::Array(
            (0..rng.below(5))
                .map(|_| rand_value(rng, depth - 1))
                .collect(),
        ),
        _ => {
            let mut m = Map::new();
            for _ in 0..rng.below(5) {
                m.insert(rand_string(rng), rand_value(rng, depth - 1));
            }
            Value::Object(m)
        }
    }
}

/// Changes one thing somewhere inside `v`: drops or replaces a member, replaces an element,
/// mutates a string's bytes or swaps a number for a boundary value. Structure-aware: a valid
/// document stays mostly valid, which byte mutation alone rarely achieves.
pub fn mutate_value(rng: &mut Rng, v: &mut serde_json::Value) {
    use serde_json::{Value, json};
    match v {
        Value::Object(m) if !m.is_empty() => {
            let k = m
                .keys()
                .nth(rng.below(m.len()))
                .cloned()
                .unwrap_or_default();
            match rng.below(4) {
                0 => {
                    m.remove(&k);
                }
                1 => {
                    m.insert(k, rand_value(rng, 2));
                }
                _ => {
                    if let Some(x) = m.get_mut(&k) {
                        mutate_value(rng, x);
                    }
                }
            }
        }
        Value::Array(a) if !a.is_empty() => {
            let i = rng.below(a.len());
            if rng.chance(1, 3) {
                a[i] = rand_value(rng, 2)
            } else {
                mutate_value(rng, &mut a[i])
            }
        }
        Value::String(s) => {
            let mut b = std::mem::take(s).into_bytes();
            mutate(rng, &mut b);
            *s = String::from_utf8_lossy(&b).into_owned();
        }
        Value::Number(_) => {
            *v = json!(*rng.pick(&[
                0u64,
                1,
                2,
                3,
                4,
                u32::MAX as u64,
                u64::MAX,
                4_000_000,
                65_536,
                65_535
            ]))
        }
        _ => *v = rand_value(rng, 1),
    }
}
