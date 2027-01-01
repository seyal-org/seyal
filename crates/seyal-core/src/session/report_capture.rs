//! Private shell OSC reports are engine input only, including when split across PTY reads.

const PREFIX: &[u8] = b"\x1b]7503;";

#[derive(Default)]
pub(super) struct Filter {
    prefix: usize,
    report: bool,
    report_escape: bool,
}

impl Filter {
    pub(super) fn feed<'a>(&mut self, bytes: &'a [u8], out: &'a mut Vec<u8>) -> &'a [u8] {
        if self.prefix == 0 && !self.report && !self.report_escape && !bytes.contains(&0x1b) {
            return bytes;
        }
        out.clear();
        for &byte in bytes {
            if self.report {
                match byte {
                    0x07 | 0x18 | 0x1a => self.report = false,
                    0x1b => {
                        self.report = false;
                        self.report_escape = true;
                    }
                    _ => {}
                }
                continue;
            }
            if std::mem::take(&mut self.report_escape) {
                if byte == b'\\' {
                    continue;
                }
                self.prefix = 1;
            }
            if PREFIX[self.prefix] == byte {
                self.prefix += 1;
                if self.prefix == PREFIX.len() {
                    self.prefix = 0;
                    self.report = true;
                }
            } else {
                out.extend_from_slice(&PREFIX[..self.prefix]);
                self.prefix = usize::from(byte == 0x1b);
                if self.prefix == 0 {
                    out.push(byte);
                }
            }
        }
        out
    }

    pub(super) fn finish(&mut self) -> &'static [u8] {
        let tail = &PREFIX[..self.prefix];
        self.prefix = 0;
        tail
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn private_report_never_reaches_capture_even_at_each_possible_split() {
        let input = b"\x1b[31mordinary\x1b]7503;private;C;6869\x07\x1b]7503;private;D;0\x1b\\\x1b[0mnormal\x1b]";
        for split in 0..input.len() {
            let mut filter = super::Filter::default();
            let mut scratch = Vec::new();
            let mut out = filter.feed(&input[..split], &mut scratch).to_vec();
            out.extend_from_slice(filter.feed(&input[split..], &mut scratch));
            out.extend_from_slice(filter.finish());
            assert_eq!(out, b"\x1b[31mordinary\x1b[0mnormal\x1b]");
        }
    }
}
