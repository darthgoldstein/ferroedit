//! Monaco's monospace line breaks computer
//! (`editor/common/viewModel/monospaceLineBreaksComputer.js`, 0.58.0):
//! where a line wraps and how far its continuation lines are indented.
//! Text is UTF-16 code units and visible columns are `f64`, as a
//! full-width character need not be a whole number of columns.

use crate::cursor::is_full_width_character;

const NONE: u8 = 0;
const BREAK_BEFORE: u8 = 1;
const BREAK_AFTER: u8 = 2;
const BREAK_IDEOGRAPHIC: u8 = 3;

const TAB: u16 = 9;
const SPACE: u16 = 32;

/// `wrappingIndent`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Indent {
    None,
    #[default]
    Same,
    Indent,
    DeepIndent,
}

impl Indent {
    pub fn parse(name: &str) -> Indent {
        match name {
            "none" => Indent::None,
            "indent" => Indent::Indent,
            "deepIndent" => Indent::DeepIndent,
            _ => Indent::Same,
        }
    }
}

/// A range of injected text with a width of its own (`widthInEm`), by
/// offsets into the text with the injections applied.
#[derive(Clone, Copy, Debug)]
pub struct FixedWidth {
    pub start: usize,
    pub end: usize,
    pub width_in_em: f64,
}

/// What breaking depends on, besides the text.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// The wrapping column, or -1 without wrapping.
    pub column: i64,
    pub tab_size: f64,
    pub halfwidth: f64,
    pub fullwidth: f64,
    pub font_size: f64,
    pub indent: Indent,
    /// `wordBreak: 'keepAll'`.
    pub keep_all: bool,
    pub wrap_escaped_line_feeds: bool,
    pub two_cell_fullwidth: bool,
    ascii: [u8; 256],
    other: Vec<(u16, u8)>,
}

/// `wordWrapBreakBeforeCharacters`' default.
pub const DEFAULT_BREAK_BEFORE: &str = "([{‘“〈《「『【〔（［｛｢£¥＄￡￥+＋";
/// `wordWrapBreakAfterCharacters`' default.
pub const DEFAULT_BREAK_AFTER: &str = " \t})]?|/&.,;¢°′″‰℃、。｡､￠，．：；？！％・･ゝゞヽヾーァィゥェォッャュョヮヵヶぁぃぅぇぉっゃゅょゎゕゖㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿ々〻ｧｨｩｪｫｬｭｮｯｰ”〉》」』】〕）］｝｣";

impl Default for Options {
    fn default() -> Options {
        let mut options = Options {
            column: -1,
            tab_size: 4.0,
            halfwidth: 1.0,
            fullwidth: 2.0,
            font_size: 14.0,
            indent: Indent::Same,
            keep_all: false,
            wrap_escaped_line_feeds: false,
            two_cell_fullwidth: false,
            ascii: [NONE; 256],
            other: Vec::new(),
        };
        options.set_break_characters(DEFAULT_BREAK_BEFORE, DEFAULT_BREAK_AFTER);
        options
    }
}

impl Options {
    pub fn set_break_characters(&mut self, before: &str, after: &str) {
        self.ascii = [NONE; 256];
        self.other.clear();
        for (characters, class) in [(before, BREAK_BEFORE), (after, BREAK_AFTER)] {
            for unit in characters.encode_utf16() {
                if unit < 256 {
                    self.ascii[unit as usize] = class;
                } else {
                    self.other.retain(|&(other, _)| other != unit);
                    self.other.push((unit, class));
                }
            }
        }
    }

    fn class(&self, unit: u16) -> u8 {
        if unit < 256 {
            return self.ascii[unit as usize];
        }
        // Hiragana and katakana, and the CJK unified ideographs with extension A.
        if matches!(unit, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF) {
            return BREAK_IDEOGRAPHIC;
        }
        self.other.iter().find(|&&(other, _)| other == unit).map_or(NONE, |&(_, class)| class)
    }

    fn columns_for_fullwidth(&self) -> f64 {
        self.fullwidth / self.halfwidth
    }

    /// The columns a full-width character occupies.
    fn fullwidth_columns(&self) -> f64 {
        if self.two_cell_fullwidth { 2.0 } else { self.columns_for_fullwidth() }
    }

    fn tab_width(&self, visible: f64) -> f64 {
        self.tab_size - (visible % self.tab_size)
    }

    fn char_width(&self, unit: u16, visible: f64) -> f64 {
        if unit == TAB {
            self.tab_width(visible)
        } else if is_full_width_character(u32::from(unit)) {
            self.fullwidth_columns()
        } else if unit < 32 {
            // The control-character substitutes are often wide.
            self.columns_for_fullwidth()
        } else {
            1.0
        }
    }

    fn pixel_width(&self, unit: u16, visible: f64) -> f64 {
        if unit == TAB {
            self.tab_width(visible) * self.halfwidth
        } else if is_full_width_character(u32::from(unit)) {
            if self.two_cell_fullwidth { 2.0 * self.halfwidth } else { self.fullwidth }
        } else if unit < 32 {
            self.fullwidth
        } else {
            self.halfwidth
        }
    }

    fn can_break(&self, previous_class: u8, unit: u16, class: u8) -> bool {
        unit != SPACE
            && ((previous_class == BREAK_AFTER && class != BREAK_AFTER)
                || (previous_class != BREAK_BEFORE && class == BREAK_BEFORE)
                || (!self.keep_all && previous_class == BREAK_IDEOGRAPHIC && class != BREAK_AFTER)
                || (!self.keep_all && class == BREAK_IDEOGRAPHIC && previous_class != BREAK_BEFORE))
    }

    /// How far continuation lines are indented, in columns.
    fn wrapped_indent(&self, text: &[u16], fixed: &[FixedWidth]) -> f64 {
        let mut indent = 0.0;
        if self.indent == Indent::None {
            return indent;
        }
        let Some(first) = text.iter().position(|&u| u != SPACE && u != TAB) else {
            return indent;
        };
        for (i, &unit) in text.iter().enumerate().take(first) {
            if fixed.first().is_some_and(|range| range.start == i) {
                break;
            }
            indent += if unit == TAB { self.tab_width(indent) } else { 1.0 };
        }
        let tabs = match self.indent {
            Indent::DeepIndent => 2,
            Indent::Indent => 1,
            _ => 0,
        };
        for _ in 0..tabs {
            indent += self.tab_width(indent);
        }
        // Stick to the start of the line if nothing would fit beside the indentation.
        if indent + self.columns_for_fullwidth() > self.column as f64 {
            indent = 0.0;
        }
        indent
    }
}

/// How a line wraps.
#[derive(Clone, Debug, PartialEq)]
pub struct Breaks {
    /// Where each view line ends, the last at the end of the text.
    pub offsets: Vec<usize>,
    /// The visible column at each of those offsets.
    pub visible: Vec<f64>,
    /// The indentation of the continuation lines, in columns.
    pub indent: f64,
}

fn is_high_surrogate(unit: u16) -> bool {
    (0xD800..=0xDBFF).contains(&unit)
}

fn is_low_surrogate(unit: u16) -> bool {
    (0xDC00..=0xDFFF).contains(&unit)
}

/// Whether `wrapOnEscapedLineFeeds` applies to a line: it has a quote and
/// a written `\n`.
pub fn wraps_at_line_feeds(text: &[u16]) -> bool {
    text.contains(&u16::from(b'"')) && text.windows(2).any(|w| w == [u16::from(b'\\'), u16::from(b'n')])
}

/// Whether the text at `i` follows a written `\n`.
fn follows_escaped_line_feed(text: &[u16], i: usize) -> bool {
    if i >= 2 && text.get(i - 1) == Some(&u16::from(b'n')) {
        let mut escapes = 0;
        for j in (0..=i - 2).rev() {
            if text[j] == u16::from(b'\\') {
                escapes += 1;
            } else {
                return escapes % 2 == 1;
            }
        }
    }
    false
}

/// Breaks a line afresh; `None` when it does not wrap. `text` has any
/// injected text applied, and `injected` says whether there is any.
pub fn compute(options: &Options, text: &[u16], fixed: &[FixedWidth], injected: bool) -> Option<Breaks> {
    let len = text.len();
    let whole = || Breaks { offsets: vec![len], visible: Vec::new(), indent: 0.0 };
    if options.column == -1 || len <= 1 {
        return injected.then(whole);
    }
    let column = options.column as f64;
    let indent = options.wrapped_indent(text, fixed);
    // The decision is taken in pixels, as injected text can be any width.
    let wrapped_width = (column - indent) * options.halfwidth;
    let mut offsets = Vec::new();
    let mut visibles = Vec::new();
    let mut break_offset = 0;
    let mut break_visible = 0.0;
    let mut break_pixels = 0.0;
    let mut breaking_width = column * options.halfwidth;
    let mut fixed_index = 0;
    // A written `\n` wraps only in a line that looks like it holds a string.
    let wraps_line_feeds = options.wrap_escaped_line_feeds && wraps_at_line_feeds(text);

    let mut previous_class;
    let mut visible;
    let mut pixels;
    let mut start;
    if fixed.first().is_some_and(|range| range.start == 0) {
        let range = fixed[0];
        previous_class = NONE;
        visible = fixed_columns(options, text, range, 0.0);
        pixels = range.width_in_em * options.font_size;
        start = range.end;
        fixed_index += 1;
    } else {
        let mut first = text[0];
        visible = options.char_width(first, 0.0);
        pixels = options.pixel_width(first, 0.0);
        start = 1;
        if is_high_surrogate(first) {
            visible += 1.0;
            pixels += options.halfwidth;
            first = text.get(1).copied().unwrap_or(0);
            start += 1;
        }
        previous_class = options.class(first);
    }

    let mut i = start;
    while i < len {
        let at = i;
        let mut unit = text[i];
        let class;
        let width;
        let pixel_width;
        let mut escaped = false;
        if fixed.get(fixed_index).is_some_and(|range| range.start == i) {
            let range = fixed[fixed_index];
            unit = 0;
            class = NONE;
            width = fixed_columns(options, text, range, visible);
            pixel_width = range.width_in_em * options.font_size;
            i = range.end - 1;
            fixed_index += 1;
        } else if is_high_surrogate(unit) {
            i += 1;
            class = NONE;
            width = 2.0;
            pixel_width = 2.0 * options.halfwidth;
        } else {
            class = options.class(unit);
            width = options.char_width(unit, visible);
            pixel_width = options.pixel_width(unit, visible);
        }
        // A written `\n` wraps.
        if wraps_line_feeds && follows_escaped_line_feed(text, at) {
            break_offset = at;
            break_visible = visible;
            break_pixels = pixels;
            escaped = true;
        } else if options.can_break(previous_class, unit, class) {
            break_offset = at;
            break_visible = visible;
            break_pixels = pixels;
        }
        visible += width;
        pixels += pixel_width;
        if pixels > breaking_width || escaped {
            if break_offset == 0 || pixels - break_pixels > wrapped_width {
                break_offset = at;
                break_visible = visible - width;
                break_pixels = pixels - pixel_width;
            }
            // Breaking at the start of the view line would leave it empty.
            if break_offset > offsets.last().copied().unwrap_or(0) {
                offsets.push(break_offset);
                visibles.push(break_visible);
                breaking_width = break_pixels + wrapped_width;
                break_offset = 0;
            }
        }
        previous_class = class;
        i += 1;
    }
    if offsets.is_empty() && !injected {
        return None;
    }
    offsets.push(len);
    visibles.push(visible);
    Some(Breaks { offsets, visible: visibles, indent })
}

fn fixed_columns(options: &Options, text: &[u16], range: FixedWidth, visible: f64) -> f64 {
    let mut width = 0.0;
    for &unit in &text[range.start..range.end.min(text.len())] {
        width += options.char_width(unit, visible + width);
    }
    width
}

/// Breaks a line again after the wrapping column changed, starting from
/// how it was broken before (`createLineBreaksFromPreviousLineBreaks`).
/// The result can differ from breaking afresh, and Monaco's is this one.
/// Not for lines with injected text or wrapped at a written `\n`.
pub fn recompute(options: &Options, previous: &Breaks, text: &[u16]) -> Option<Breaks> {
    let len = text.len();
    if options.column == -1 || len <= 1 {
        return None;
    }
    let column = options.column as f64;
    let indent = options.wrapped_indent(text, &[]);
    let wrapped_column = column - indent;
    let before = &previous.offsets;
    let before_visible = &previous.visible;
    let count = before.len();
    let mut offsets: Vec<usize> = Vec::new();
    let mut visibles: Vec<f64> = Vec::new();
    let mut last = 0usize;
    let mut last_visible = 0.0;
    let mut breaking_column = column;
    let nearest = |mut index: usize, breaking_column: f64| {
        let mut best = (before_visible[index] - breaking_column).abs();
        while index + 1 < count {
            let distance = (before_visible[index + 1] - breaking_column).abs();
            if distance >= best {
                break;
            }
            best = distance;
            index += 1;
        }
        index
    };
    // -1 when a tab was met walking back from the first break.
    let mut index = nearest(0, breaking_column) as isize;
    while index < count as isize {
        let (mut from, mut from_visible) =
            if index < 0 { (0, 0.0) } else { (before[index as usize], before_visible[index as usize]) };
        if last > from {
            from = last;
            from_visible = last_visible;
        }
        let mut break_offset = 0usize;
        let mut break_visible = 0.0;
        let mut forced = 0usize;
        let mut forced_visible = 0.0;
        // First as far right as fits.
        if from_visible <= breaking_column {
            let mut visible = from_visible;
            let mut previous_class = if from == 0 { NONE } else { options.class(text[from - 1]) };
            let mut fits = true;
            let mut i = from;
            while i < len {
                let at = i;
                let unit = text[i];
                let class;
                let width;
                if is_high_surrogate(unit) {
                    i += 1;
                    class = NONE;
                    width = 2.0;
                } else {
                    class = options.class(unit);
                    width = options.char_width(unit, visible);
                }
                if at > last && options.can_break(previous_class, unit, class) {
                    break_offset = at;
                    break_visible = visible;
                }
                visible += width;
                if visible > breaking_column {
                    if at > last {
                        forced = at;
                        forced_visible = visible - width;
                    } else {
                        forced = i + 1;
                        forced_visible = visible;
                    }
                    if visible - break_visible > wrapped_column {
                        break_offset = 0;
                    }
                    fits = false;
                    break;
                }
                previous_class = class;
                i += 1;
            }
            if fits {
                if !offsets.is_empty() {
                    offsets.push(before[count - 1]);
                    visibles.push(before_visible[count - 1]);
                }
                break;
            }
        }
        if break_offset == 0 {
            // Search leftwards.
            let mut visible = from_visible;
            let mut unit = text.get(from).copied().unwrap_or(0);
            let mut class = options.class(unit);
            let mut hit_tab = false;
            let mut i = from as isize - 1;
            while i >= last as isize {
                let at = i as usize + 1;
                let previous_unit = text[i as usize];
                if previous_unit == TAB {
                    // A tab's width is only known going forwards.
                    hit_tab = true;
                    break;
                }
                let previous_class;
                let previous_width;
                if is_low_surrogate(previous_unit) {
                    i -= 1;
                    previous_class = NONE;
                    previous_width = 2.0;
                } else {
                    previous_class = options.class(previous_unit);
                    previous_width =
                        if is_full_width_character(u32::from(previous_unit)) { options.fullwidth_columns() } else { 1.0 };
                }
                if visible <= breaking_column {
                    if forced == 0 {
                        forced = at;
                        forced_visible = visible;
                    }
                    if visible <= breaking_column - wrapped_column {
                        break;
                    }
                    if options.can_break(previous_class, unit, class) {
                        break_offset = at;
                        break_visible = visible;
                        break;
                    }
                }
                visible -= previous_width;
                unit = previous_unit;
                class = previous_class;
                i -= 1;
            }
            if break_offset != 0 {
                let remaining = wrapped_column - (forced_visible - break_visible);
                if remaining <= options.tab_size {
                    let at_forced = text.get(forced).copied().unwrap_or(0);
                    let width = if is_high_surrogate(at_forced) {
                        2.0
                    } else {
                        options.char_width(at_forced, forced_visible)
                    };
                    // Not worth a needless extra line.
                    if remaining - width < 0.0 {
                        break_offset = 0;
                    }
                }
            }
            if hit_tab {
                index -= 1;
                continue;
            }
        }
        if break_offset == 0 {
            break_offset = forced;
            break_visible = forced_visible;
        }
        if break_offset <= last {
            // Advance by at least one character.
            let unit = text.get(last).copied().unwrap_or(0);
            if is_high_surrogate(unit) {
                break_offset = last + 2;
                break_visible = last_visible + 2.0;
            } else {
                break_offset = last + 1;
                break_visible = last_visible + options.char_width(unit, last_visible);
            }
        }
        last = break_offset;
        offsets.push(break_offset);
        last_visible = break_visible;
        visibles.push(break_visible);
        breaking_column = break_visible + wrapped_column;
        while index < 0 || (index < count as isize && before_visible[index as usize] < break_visible) {
            index += 1;
        }
        // Past the end the distances are all NaN in Monaco, so the index stays.
        if index < count as isize {
            index = nearest(index as usize, breaking_column) as isize;
        }
    }
    if offsets.is_empty() {
        return None;
    }
    Some(Breaks { offsets, visible: visibles, indent })
}
