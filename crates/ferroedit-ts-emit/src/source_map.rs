//! `createSourceMapGenerator`

#[derive(Clone, Copy, Default, PartialEq)]
struct Mapping {
    generated_line: u32,
    generated_column: u32,
    source_index: u32,
    source_line: u32,
    source_column: u32,
    has_source: bool,
}

#[derive(Default)]
pub struct Generator {
    mappings: String,
    pending: Option<Mapping>,
    last: Option<Mapping>,
    /// What the next written position is relative to.
    line: u32,
    column: u32,
    source_index: u32,
    source_line: u32,
    source_column: u32,
    /// The sources in the order of their first use, and the one now written from.
    sources: Vec<usize>,
    current: u32,
}

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

impl Generator {
    /// `addSource`: the positions added from now on are of the source known as `key`.
    pub fn set_source(&mut self, key: usize) {
        let index = self.sources.iter().position(|&s| s == key).unwrap_or_else(|| {
            self.sources.push(key);
            self.sources.len() - 1
        });
        self.current = index as u32;
    }

    /// The keys of the sources, in the order the map names them.
    pub fn sources(&self) -> &[usize] {
        &self.sources
    }

    pub fn add(&mut self, generated_line: u32, generated_column: u32, source_line: u32, source_column: u32) {
        let new = self.pending.is_none_or(|p| {
            p.generated_line != generated_line
                || p.generated_column != generated_column
                // The source goes back.
                || p.source_index == self.current && (p.source_line > source_line || p.source_line == source_line && p.source_column > source_column)
        });
        if new {
            self.commit();
            self.pending = Some(Mapping { generated_line, generated_column, ..Mapping::default() });
        }
        if let Some(pending) = &mut self.pending {
            pending.source_index = self.current;
            pending.source_line = source_line;
            pending.source_column = source_column;
            pending.has_source = true;
        }
    }

    fn commit(&mut self) {
        let Some(mapping) = self.pending else { return };
        if self.last == Some(mapping) {
            return;
        }
        if self.line < mapping.generated_line {
            while self.line < mapping.generated_line {
                self.mappings.push(';');
                self.line += 1;
            }
            self.column = 0;
        } else if self.last.is_some() {
            self.mappings.push(',');
        }
        self.number(i64::from(mapping.generated_column) - i64::from(self.column));
        self.column = mapping.generated_column;
        if mapping.has_source {
            self.number(i64::from(mapping.source_index) - i64::from(self.source_index));
            self.source_index = mapping.source_index;
            self.number(i64::from(mapping.source_line) - i64::from(self.source_line));
            self.source_line = mapping.source_line;
            self.number(i64::from(mapping.source_column) - i64::from(self.source_column));
            self.source_column = mapping.source_column;
        }
        self.last = Some(mapping);
    }

    /// A base64 VLQ.
    fn number(&mut self, value: i64) {
        let mut value = if value < 0 { ((-value) << 1) | 1 } else { value << 1 };
        loop {
            let mut digit = value & 31;
            value >>= 5;
            if value > 0 {
                digit |= 32;
            }
            self.mappings.push(char::from(DIGITS[digit as usize]));
            if value == 0 {
                break;
            }
        }
    }

    /// The `mappings` of everything added.
    pub fn finish(mut self) -> String {
        self.commit();
        self.mappings
    }
}
