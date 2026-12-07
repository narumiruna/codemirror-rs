//! Lossless private spelling for scanners that require a Rust `str` but must
//! consume one UTF-16 unit at a time. The spelling is not source text.
use super::StringStream as UnitStream;
use crate::stream_parser::StringStream;
use std::num::NonZeroUsize;

/// One scalar per unit. The disjoint supplementary range cannot be present
/// as a literal unit, even if the source contains every possible `u16`.
fn encode(unit: u16) -> char {
    char::from_u32(unit.into())
        .unwrap_or_else(|| char::from_u32(0xf0000 + u32::from(unit - 0xd800)).unwrap())
}
/// Decode a scalar from `ScannerLine::text`. Do not use on source text.
pub fn decode(ch: char) -> u16 {
    match ch as u32 {
        slot @ 0xf0000..=0xf07ff => (slot - 0xf0000) as u16 + 0xd800,
        bmp => u16::try_from(bmp).expect("not a unit scanner scalar"),
    }
}

#[derive(Debug)]
pub struct ScannerLine {
    text: String,
    units: Vec<u16>,
    offsets: Vec<usize>,
}
impl ScannerLine {
    pub fn new(units: Vec<u16>) -> Self {
        let mut text = String::with_capacity(units.len());
        let mut offsets = Vec::with_capacity(units.len() + 1);
        for &u in &units {
            offsets.push(text.len());
            text.push(encode(u));
        }
        offsets.push(text.len());
        Self {
            text,
            units,
            offsets,
        }
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn units(&self) -> &[u16] {
        &self.units
    }
    /// Index of a known boundary in the scanner spelling.
    pub fn unit(&self, byte: usize) -> usize {
        self.offsets
            .binary_search(&byte)
            .expect("not a unit boundary")
    }
    pub fn byte(&self, unit: usize) -> usize {
        self.offsets[unit]
    }
    pub fn len(&self) -> usize {
        self.units.len()
    }
    pub fn is_empty(&self) -> bool {
        self.units.is_empty()
    }
    pub fn stream(&self, tab: NonZeroUsize, indent: usize) -> StringStream<'_> {
        let mut stream = StringStream::new(&self.text, tab, indent);
        stream.unit_line = Some(self);
        stream
    }
    pub(crate) fn cursor(&self, s: &StringStream<'_>) -> UnitStream<'_> {
        let mut raw = UnitStream::new(&self.units, s.tab_size, s.indent_unit);
        if let Some(n) = s.indentation_override {
            raw = raw.with_indentation_override(n);
        }
        raw.start = self.unit(s.start()) as isize;
        raw.pos = self.unit(s.pos()) as isize;
        raw
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_unit_has_a_distinct_one_column_spelling() {
        let line = ScannerLine::new((0..=u16::MAX).collect());
        for (i, (byte, ch)) in line.text().char_indices().enumerate() {
            assert_eq!(decode(ch), i as u16);
            assert_eq!(line.byte(i), byte);
            assert_eq!(line.unit(byte), i);
        }
        let mut s = line.stream(1.try_into().unwrap(), 2);
        s.skip_to_end();
        s.start_token();
        assert_eq!(s.column_utf16(), 65536);
    }
}
