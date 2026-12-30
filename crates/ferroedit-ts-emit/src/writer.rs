//! `createTextWriter`

pub const INDENT_SIZE: usize = 4;

#[derive(Default)]
pub struct Writer {
    pub out: Vec<u16>,
    indent: usize,
    at_line_start: bool,
    pub line: u32,
    line_pos: usize,
    trailing_comment: bool,
    new_line: Vec<u16>,
}

impl Writer {
    pub fn new(new_line: &str) -> Writer {
        Writer { at_line_start: true, new_line: new_line.encode_utf16().collect(), ..Writer::default() }
    }

    fn update(&mut self, from: usize) {
        // Line breaks within what was just written.
        let mut last = None;
        let mut i = from;
        while i < self.out.len() {
            let c = self.out[i];
            if c == 13 {
                if self.out.get(i + 1) == Some(&10) {
                    i += 1;
                }
                self.line += 1;
                last = Some(i + 1);
            } else if c == 10 || c == 0x2028 || c == 0x2029 {
                self.line += 1;
                last = Some(i + 1);
            }
            i += 1;
        }
        match last {
            Some(pos) => {
                self.line_pos = pos;
                self.at_line_start = pos == self.out.len();
            }
            None => self.at_line_start = false,
        }
    }

    fn text(&mut self, s: &[u16]) {
        if s.is_empty() {
            return;
        }
        if self.at_line_start {
            self.out.extend(std::iter::repeat_n(32u16, self.indent * INDENT_SIZE));
            self.at_line_start = false;
        }
        let from = self.out.len();
        self.out.extend_from_slice(s);
        self.update(from);
    }

    pub fn write(&mut self, s: &[u16]) {
        if !s.is_empty() {
            self.trailing_comment = false;
        }
        self.text(s);
    }

    pub fn write_str(&mut self, s: &str) {
        let units: Vec<u16> = s.encode_utf16().collect();
        self.write(&units);
    }

    pub fn write_comment(&mut self, s: &[u16]) {
        if !s.is_empty() {
            self.trailing_comment = true;
        }
        self.text(s);
    }

    pub fn raw_write(&mut self, s: &[u16]) {
        let from = self.out.len();
        self.out.extend_from_slice(s);
        self.update(from);
        self.trailing_comment = false;
    }

    pub fn write_line(&mut self, force: bool) {
        if !self.at_line_start || force {
            self.out.extend_from_slice(&self.new_line);
            self.line += 1;
            self.line_pos = self.out.len();
            self.at_line_start = true;
            self.trailing_comment = false;
        }
    }

    pub fn space(&mut self) {
        self.write(&[32]);
    }

    pub fn increase_indent(&mut self) {
        self.indent += 1;
    }

    pub fn decrease_indent(&mut self) {
        self.indent = self.indent.saturating_sub(1);
    }

    pub fn indent(&self) -> usize {
        self.indent
    }

    pub fn column(&self) -> usize {
        if self.at_line_start { self.indent * INDENT_SIZE } else { self.out.len() - self.line_pos }
    }

    pub fn is_at_start_of_line(&self) -> bool {
        self.at_line_start
    }

    pub fn has_trailing_comment(&self) -> bool {
        self.trailing_comment
    }

    pub fn has_trailing_whitespace(&self) -> bool {
        self.out.last().is_some_and(|&c| ferroedit_ts_syntax::chars::is_white_space_like(i32::from(c)))
    }
}
