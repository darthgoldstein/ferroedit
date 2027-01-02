//! The view's rendered lines for one window: token spans, injected
//! text, decoration classes and boxes, the current line, and soft
//! wrapping, from the text, its tokens and the decorations there.

use std::collections::{BTreeMap, HashSet};

use serde::Deserialize;


/// Text a decoration injects before or after its range.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InjectedText {
    pub content: String,
    pub class_name: String,
    pub style: String,
}

/// What the view reads of a decoration. An empty class is no class.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Decoration {
    /// `[startLine, startColumn, endLine, endColumn]`.
    pub range: [usize; 4],
    pub class_name: String,
    pub whole_line: bool,
    pub fill_line_on_line_break: bool,
    pub z_index: i32,
    pub margin_class: String,
    pub glyph_class: String,
    pub glyph_lane: u32,
    pub lines_class: String,
    pub first_line_class: String,
    pub lines_tooltip: String,
    pub inline_class: String,
    pub before_class: String,
    pub after_class: String,
    pub hide_in_comments: bool,
    pub hide_in_strings: bool,
    pub before: Option<InjectedText>,
    pub after: Option<InjectedText>,
    /// Identifies an injected part to mouse events.
    pub key: String,
    /// The order of injected texts at one offset.
    pub order: u64,
}

/// One injected-text span of a line: text that is not in the model,
/// rendered at a model offset. `column` is the model column a click on
/// it maps to.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InjectedSpan {
    pub offset: u32,
    pub text: String,
    pub class_name: String,
    pub style: String,
    pub key: String,
    pub column: u32,
}

/// A rendered line. Offsets are UTF-16 units from its start.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ViewLine {
    pub n: u32,
    /// Token spans: `[endOffset, className, backgroundOrEmpty]`.
    pub spans: Vec<(u32, String, String)>,
    /// Whole-line decoration classes.
    pub line_classes: Vec<String>,
    /// Margin (glyph/lines decorations) classes.
    pub margin_classes: Vec<String>,
    /// Inline decoration spans: `[startOffset, endOffset, className]`.
    pub inline: Vec<(u32, u32, String)>,
    /// Overlay decoration boxes:
    /// `[startOffset, endOffset, className, whole, zIndex]`.
    pub overlays: Vec<(u32, u32, String, u32, i32)>,
    pub current: bool,
    /// A cursor on this line has an empty selection (the exact
    /// current-line highlight applies).
    pub current_exact: bool,
    /// The cursor's own line (active line number), which differs from
    /// `current` when the cursor line is hidden: the highlight renders
    /// on the nearest visible line, the number does not.
    pub active: bool,
    /// Final-newline rendering: 1 dimmed number, 2 no number.
    pub final_newline: u32,
    pub continuation: bool,
    /// The offset in the model line where this view line starts.
    pub start: u32,
    /// The columns of indentation a continuation line starts with.
    pub wrap_indent: u32,
    /// The offset where the line wraps on to the next view line; 0 on a
    /// line's last view line.
    pub wraps_at: u32,
    /// The visible column of the model line a continuation line starts
    /// at, which its tab stops count from (`startVisibleColumn`).
    pub start_visible: u32,
    /// `[className, laneIndex]` per glyph-margin decoration.
    pub glyph_classes: Vec<(String, u32)>,
    pub lines_decorations_classes: Vec<String>,
    pub lines_decorations_tooltip: String,
    pub indent: u32,
    pub injected: Vec<InjectedSpan>,
    /// Extra height above this line within the window (view zones, as
    /// code lens reserves), in pixels.
    pub top_offset: f64,
}

/// The window to render and what the editor holds of it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Window {
    /// The view lines to render.
    pub first: usize,
    pub last: usize,
    pub line_count: usize,
    /// `[start, end]` model lines that folding hides, ascending.
    pub hidden: Vec<(usize, usize)>,
    /// `[keyLine, height]` per view zone, by key line.
    pub zones: Vec<(usize, f64)>,
    /// Zones inside wrapped lines: the line, how many of its view lines
    /// are above, and the height.
    #[serde(default)]
    pub mid_zones: Vec<(usize, usize, f64)>,
    /// The glyph margin widgets that show: the model line, which of its
    /// view lines, the lane's index and the z-index.
    #[serde(default)]
    pub glyph_widgets: Vec<(usize, usize, u32, i32)>,
    /// `[startLine, startColumn, endLine, endColumn, positionLine,
    /// positionColumn]`, the primary first.
    pub selections: Vec<[usize; 6]>,
    /// The cursor positions shown at the end of the view line before.
    #[serde(default)]
    pub row_ends: Vec<[usize; 2]>,
    pub tab_size: usize,
    /// `renderFinalNewline`.
    pub final_newline: String,
    /// With wrapping, `[line, index, start, end, indent]` for each view
    /// line of the window.
    pub segments: Vec<[usize; 5]>,
    pub decorations: Vec<Decoration>,
    /// `[line, lanes]` for the lines with glyph decorations.
    pub glyph_lanes: Vec<(usize, Vec<u32>)>,
    /// The theme's colours by the ids in token metadata.
    pub color_map: Vec<Option<String>>,
}

impl Window {
    fn is_hidden(&self, line: usize) -> bool {
        self.hidden.iter().any(|&(start, end)| start <= line && line <= end)
    }

    /// The model line on a view line.
    pub fn model_line(&self, view_line: usize) -> usize {
        let mut line = view_line;
        for &(start, end) in &self.hidden {
            if start > line {
                break;
            }
            line += end - start + 1;
        }
        line
    }

    /// The lines holding a cursor's highlight, each with whether one of
    /// its selections is empty. A hidden cursor line highlights the
    /// nearest visible one.
    fn current_lines(&self) -> BTreeMap<usize, bool> {
        let mut current = BTreeMap::new();
        for &[start_line, start_column, end_line, end_column, line, _] in &self.selections {
            let hidden = self.hidden.iter().find(|&&(start, end)| start <= line && line <= end);
            let effective = match hidden {
                Some(&(_, end)) if end < self.line_count => end + 1,
                Some(&(start, _)) => start.saturating_sub(1),
                None => line,
            };
            let empty = start_line == end_line && start_column == end_column;
            *current.entry(effective).or_insert(false) |= empty;
        }
        current
    }
}

/// Token spans from `[endOffset, metadata]` pairs.
pub fn token_spans(
    tokens: &[u32],
    len: usize,
    color_map: &[Option<String>],
) -> Vec<(u32, String, String)> {
    tokens
        .chunks_exact(2)
        .map(|pair| {
            let (end, metadata) = (pair[0], pair[1]);
            let font_style = (metadata >> 11) & 0xf;
            let mut class = format!("mtk{}", (metadata >> 15) & 0x1ff);
            for (bit, name) in [(1, " mtki"), (2, " mtkb"), (4, " mtku"), (8, " mtks")] {
                if font_style & bit != 0 {
                    class.push_str(name);
                }
            }
            let background = (metadata >> 24) & 0xff;
            let background = match color_map.get(background as usize) {
                Some(Some(color)) if background != 2 => color.clone(),
                _ => String::new(),
            };
            (end.min(len as u32), class, background)
        })
        .collect()
}

/// The standard token type (1 comment, 2 string) of the token at `offset`.
fn token_type_at(tokens: &[u32], offset: usize) -> u32 {
    tokens
        .chunks_exact(2)
        .find(|pair| pair[0] as usize > offset)
        .map_or(0, |pair| (pair[1] >> 8) & 3)
}

const DIFF_CLASSES: [&str; 7] = [
    "line-insert",
    "line-delete",
    "char-insert",
    "char-delete",
    "char-insert diff-range-empty",
    "char-delete diff-range-empty",
    "diff-unchanged-lines",
];

/// Monaco's order of overlay boxes within one zIndex: the diff editor's
/// whole-line char boxes, then line boxes, then char boxes.
fn overlay_rank(class: &str, whole: u32) -> u8 {
    if class.contains("char-") && whole == 1 {
        0
    } else if class.contains("line-") {
        1
    } else if class.contains("char-") {
        2
    } else {
        3
    }
}

/// The rendered lines of the window, each with its text, and the
/// longest line's length. `line` answers a model line's text and its
/// encoded tokens.
pub fn build(
    window: &Window,
    mut line: impl FnMut(usize) -> (Vec<u16>, Vec<u32>),
) -> (Vec<(ViewLine, Vec<u16>)>, usize) {
    let mut out = Vec::new();
    let mut max_len = 0;
    let current_lines = window.current_lines();
    let first_model = window.model_line(window.first);
    let mut zone_offset = 0.0;
    let mut zone = window.zones.partition_point(|&(key, _)| key < first_model);
    let mut mid = window.mid_zones.partition_point(|&(line, _, _)| line < first_model);
    // Without wrapping a view line is a whole model line.
    let segments: Vec<[usize; 5]> = if window.segments.is_empty() {
        (window.first..=window.last).map(|v| [window.model_line(v), 0, 0, usize::MAX, 0]).collect()
    } else {
        window.segments.clone()
    };
    for segments in segments.chunk_by(|a, b| a[0] == b[0]) {
        let n = segments[0][0];
        let (text, tokens) = line(n);
        let len = text.len();
        max_len = max_len.max(len);
        let spans = token_spans(&tokens, len, &window.color_map);
        let mut built = ViewLine { n: n as u32, ..ViewLine::default() };
        let mut inline: Vec<(usize, usize, &str)> = Vec::new();
        // Glyphs: the offsets their range covers, lane, z-index, class.
        let mut glyphs: Vec<(usize, usize, u32, i32, &str)> = Vec::new();
        let mut overlays: Vec<(usize, usize, String, u32, i32)> = Vec::new();
        let mut injected: Vec<(InjectedSpan, u64)> = Vec::new();
        for d in &window.decorations {
            let [start_line, start_column, end_line, end_column] = d.range;
            if start_line > n || end_line < n {
                continue;
            }
            let start = if start_line == n { start_column.saturating_sub(1) } else { 0 };
            let end = if end_line == n { end_column.saturating_sub(1) } else { len };
            if d.hide_in_comments || d.hide_in_strings {
                let kind = token_type_at(&tokens, start);
                if (d.hide_in_comments && kind == 1) || (d.hide_in_strings && kind == 2) {
                    continue;
                }
            }
            // A `className` is a box over the range, never a class on the
            // line. A range running past the line end fills to the text's
            // end, or to the content width with
            // `shouldFillLineOnLineBreak` (and for the diff editor's boxes).
            if !d.class_name.is_empty() {
                let whole = if d.whole_line {
                    1
                } else if end_line > n
                    && (d.fill_line_on_line_break || DIFF_CLASSES.contains(&d.class_name.as_str()))
                {
                    2
                } else {
                    0
                };
                let (from, to) = if d.whole_line { (0, len) } else { (start, end) };
                overlays.push((from, to, format!("cdr {}", d.class_name), whole, d.z_index));
            }
            if !d.margin_class.is_empty() {
                built.margin_classes.push(format!("cmdr {}", d.margin_class));
            }
            if !d.glyph_class.is_empty() {
                let lane = window
                    .glyph_lanes
                    .iter()
                    .find(|(line, _)| *line == n)
                    .and_then(|(_, lanes)| lanes.iter().position(|&lane| lane == d.glyph_lane))
                    .unwrap_or(0);
                glyphs.push((start, end, lane as u32, d.z_index, &d.glyph_class));
            }
            if !d.lines_class.is_empty() {
                built.lines_decorations_classes.push(format!("cldr {}", d.lines_class));
            }
            if !d.first_line_class.is_empty() && start_line == n {
                built.lines_decorations_classes.push(format!("cldr {}", d.first_line_class));
                if !d.lines_tooltip.is_empty() {
                    built.lines_decorations_tooltip = d.lines_tooltip.clone();
                }
            }
            if !d.inline_class.is_empty() {
                inline.push((start, end, &d.inline_class));
            }
            if !d.before_class.is_empty() && start_line == n {
                inline.push((start, start, &d.before_class));
            }
            for (text_options, at_line, column) in [
                (&d.before, start_line, start_column),
                (&d.after, end_line, end_column),
            ] {
                let Some(options) = text_options else { continue };
                if at_line != n {
                    continue;
                }
                let offset = column.saturating_sub(1);
                let token_class = spans
                    .iter()
                    .find(|span| span.0 as usize > offset)
                    .or(spans.last())
                    .map_or("", |span| span.1.as_str());
                let class_name = [token_class, options.class_name.as_str()]
                    .into_iter()
                    .filter(|class| !class.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                injected.push((
                    InjectedSpan {
                        offset: offset as u32,
                        text: options.content.clone(),
                        class_name,
                        style: options.style.clone(),
                        key: d.key.clone(),
                        column: column as u32,
                    },
                    d.order,
                ));
            }
            if !d.after_class.is_empty() {
                if end_line == n {
                    inline.push((end, end, &d.after_class));
                } else if start_line == n && window.is_hidden(n + 1) {
                    // A collapsed region: the after content (the ellipsis)
                    // renders at the end of its first, visible line.
                    inline.push((len, len, &d.after_class));
                }
            }
        }
        injected.sort_by_key(|(span, order)| (span.offset, *order));
        while let Some(&(_, height)) = window.zones.get(zone).filter(|&&(key, _)| key <= n) {
            zone_offset += height;
            zone += 1;
        }
        built.top_offset = zone_offset;
        let mut seen = HashSet::new();
        inline.retain(|entry| seen.insert(*entry));
        let mut seen = HashSet::new();
        overlays.retain(|entry| seen.insert(entry.clone()));
        overlays.sort_by_key(|(_, _, class, whole, z)| (*z, overlay_rank(class, *whole)));
        let mut indent = 0;
        for &unit in &text {
            match unit {
                0x20 => indent += 1,
                0x09 => indent += if window.tab_size == 0 { 4 } else { window.tab_size },
                _ => break,
            }
        }
        built.indent = indent as u32;
        built.current_exact = current_lines.get(&n).copied().unwrap_or(false);
        built.active = window.selections.first().is_some_and(|s| s[4] == n);
        built.final_newline = if n == window.line_count && len == 0 {
            match window.final_newline.as_str() {
                "off" => 2,
                "on" => 0,
                _ => 1,
            }
        } else {
            0
        };

        for &[_, index, start, end, indent] in segments {
            let end = end.min(len);
            let start = start.min(end);
            let last = end == len;
            let pad = if index > 0 { indent } else { 0 };
            while let Some(&(line, above, height)) = window.mid_zones.get(mid) {
                if (line, above) > (n, index) {
                    break;
                }
                zone_offset += height;
                mid += 1;
            }
            let mut piece = built.clone();
            piece.top_offset = zone_offset;
            piece.glyph_classes = glyph_classes(
                glyphs.iter().filter(|g| g.1 >= start && (g.0 < end || last)),
                window.glyph_widgets.iter().filter(|w| w.0 == n && w.1 == index),
            );
            piece.continuation = index > 0;
            piece.start = start as u32;
            piece.wrap_indent = pad as u32;
            if index > 0 {
                let tab = if window.tab_size == 0 { 4 } else { window.tab_size };
                piece.start_visible =
                    crate::cursor::visible_column_from_column(&text, start + 1, tab as usize) as u32;
            }
            piece.wraps_at = if last { 0 } else { end as u32 };
            // The column offset in the view line of one in the model line.
            let shift = |offset: usize| {
                if offset < start { 0 } else { (offset - start + pad) as u32 }
            };
            // An empty range belongs to one view line; others to each
            // they reach into.
            let here = |a: usize, b: usize| {
                if a == b {
                    a >= start && (a < end || (last && a >= end))
                } else {
                    b > start && (a < end || (last && a >= end))
                }
            };
            piece.injected = injected
                .iter()
                .filter(|(span, _)| here(span.offset as usize, span.offset as usize))
                .map(|(span, _)| InjectedSpan { offset: shift(span.offset as usize), ..span.clone() })
                .collect();
            piece.spans = spans
                .iter()
                .filter(|span| span.0 as usize > start)
                .map(|(to, class, background)| {
                    (shift((*to as usize).min(end)), class.clone(), background.clone())
                })
                .collect();
            piece.inline = inline
                .iter()
                .filter(|&&(a, b, _)| here(a, b))
                .map(|&(a, b, class)| (shift(a), shift(b), class.to_string()))
                .collect();
            piece.overlays = overlays
                .iter()
                .filter(|(a, b, _, whole, _)| *whole != 0 || here(*a, *b))
                .map(|(a, b, class, whole, z)| (shift(*a), shift(*b), class.clone(), *whole, *z))
                .collect();
            piece.current = current_lines.contains_key(&n)
                && (window.selections.iter().any(|selection| {
                    let at_end = window.row_ends.contains(&[selection[4], selection[5]]);
                    let offset = selection[5].saturating_sub(1 + usize::from(at_end));
                    selection[4] == n && offset >= start && (offset < end || (offset >= end && last))
                }) || (index == 0 && !window.selections.iter().any(|s| s[4] == n)));
            let mut piece_text = vec![u16::from(b' '); pad];
            piece_text.extend_from_slice(&text[start..end]);
            out.push((piece, piece_text));
        }
    }
    (out, max_len)
}

/// `WhitespaceOverlay._applyRenderWhitespace`: the offsets of a view
/// line that show a mark, and whether each is a tab. `selected` holds
/// the selections on the line when only those show; `indent` is a
/// continuation line's indentation, and `continues` that the model line
/// goes on in the next view line.
pub fn whitespace_marks(
    text: &[u16],
    mode: &str,
    selected: Option<&[(usize, usize)]>,
    indent: usize,
    continues: bool,
) -> Vec<(usize, bool)> {
    const TAB: u16 = 9;
    const SPACE: u16 = 32;
    if mode == "none"
        || (mode == "selection" && selected.is_none_or(<[_]>::is_empty))
        || (mode == "trailing" && continues)
    {
        return Vec::new();
    }
    let len = text.len();
    let blank = |unit: u16| unit == TAB || unit == SPACE;
    let first = text.iter().position(|&unit| !blank(unit));
    let (first, last) = match first {
        Some(first) => (first, text.iter().rposition(|&unit| !blank(unit)).unwrap_or(first)),
        None => (len, len),
    };
    let mut current = 0;
    let mut marks = Vec::new();
    for index in indent..len {
        let unit = text[index];
        let mut selection = selected.and_then(|list| list.get(current));
        if selection.is_some_and(|&(_, to)| to <= index) {
            current += 1;
            selection = selected.and_then(|list| list.get(current));
        }
        if !blank(unit) {
            continue;
        }
        if mode == "trailing" && first != len && index <= last {
            continue;
        }
        if mode == "boundary" {
            let inside = index >= first && index <= last;
            let space_at = |i: Option<usize>| i.and_then(|i| text.get(i)) == Some(&SPACE);
            if inside && unit == SPACE && !space_at(index.checked_sub(1)) && !space_at(Some(index + 1)) {
                continue;
            }
            // One space at the end of a wrapped view line stays plain.
            let alone = index.checked_sub(1).is_none_or(|i| !blank(text[i]));
            if continues && index == len - 1 && unit == SPACE && alone {
                continue;
            }
        }
        if selected.is_some() && !selection.is_some_and(|&(from, to)| from <= index && index < to) {
            continue;
        }
        marks.push((index, unit == TAB));
    }
    marks
}

/// `_renderCircle` and `_renderArrow`: the SVG path of one mark whose
/// character starts at `left`.
pub fn whitespace_path(tab: bool, left: f64, space_width: f64, line_height: f64) -> String {
    let middle = line_height / 2.0;
    if !tab {
        let radius = (space_width / 7.0 * 100.0).round() / 100.0;
        let center = ((left + space_width / 2.0) * 100.0).round() / 100.0;
        let diameter = radius * 2.0;
        return format!(
            "M {:.2} {middle:.2} a {radius} {radius} 0 1 0 {diameter:.2} 0 a {radius} {radius} 0 1 0 -{diameter:.2} 0 Z ",
            center - radius
        );
    }
    let stroke = space_width / 7.0;
    let (y1, x2) = (stroke / 2.0, 100.0 / 125.0 * space_width);
    let x3 = x2 - 0.2 * x2;
    let y3 = y1 + 0.2 * x2;
    let x4 = x3 + 0.1 * x2;
    let y4 = y3 + 0.1 * x2;
    let x5 = x4 + 0.35 * x2;
    let y5 = y4 - 0.35 * x2;
    let points = [
        (0.0, y1), (x2, y1), (x3, y3), (x4, y4), (x5, y5),
        (x5, -y5), (x4, -y4), (x3, -y3), (x2, -y1), (0.0, -y1),
    ];
    let path: Vec<String> = points
        .iter()
        .map(|&(x, y)| format!("{:.2} {:.2}", left + x, middle + y))
        .collect();
    format!("M {} Z ", path.join(" L "))
}

/// A character the view writes as another one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shown {
    /// As this character, in the token's own span.
    As(u16),
    /// A control character in a span of its own, as this character with
    /// a label drawn after it.
    Control(u16, Option<String>),
}

/// `_renderLine` and `extractControlCharacters`: how a character that is
/// not written as itself shows. `controls` is `renderControlCharacters`.
/// The written text keeps one unit for one, so that offsets stay columns.
pub fn shown_unit(unit: u16, controls: bool) -> Option<Shown> {
    match unit {
        0 if controls => Some(Shown::Control(0x2400, None)),
        0 | 0xFEFF | 0x2028 | 0x2029 | 0x85 => Some(Shown::As(0xFFFD)),
        9 => None,
        1..=31 if controls => Some(Shown::Control(0x2400 + unit, None)),
        127 if controls => Some(Shown::Control(0x2421, None)),
        // The directional formatting characters.
        0x202A..=0x202E | 0x2066..=0x2069 | 0x200E | 0x200F | 0x061C if controls => {
            Some(Shown::Control(0x200C, Some(format!("[U+{unit:04X}]"))))
        }
        _ => None,
    }
}

/// `GlyphMarginWidgets.prepareRender` for a view line's decoration
/// glyphs: in each lane those of the highest z-index join into one, and a
/// widget at least as high takes their place.
fn glyph_classes<'a>(
    glyphs: impl Iterator<Item = &'a (usize, usize, u32, i32, &'a str)>,
    widgets: impl Iterator<Item = &'a (usize, usize, u32, i32)> + Clone,
) -> Vec<(String, u32)> {
    let mut sorted: Vec<(u32, i32, &str)> = glyphs.map(|g| (g.2, g.3, g.4)).collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.cmp(b.2)));
    sorted
        .chunk_by(|a, b| a.0 == b.0)
        .filter_map(|lane| {
            let (at, top) = (lane[0].0, lane[0].1);
            if widgets.clone().any(|w| w.2 == at && w.3 >= top) {
                return None;
            }
            let mut classes: Vec<&str> = lane.iter().take_while(|g| g.1 == top).map(|g| g.2).collect();
            classes.dedup();
            Some((classes.join(" "), at))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn spans_wrapping_and_decorations() {
        let window = Window {
            first: 1,
            last: 2,
            line_count: 4,
            hidden: vec![(2, 3)],
            zones: vec![(0, 10.0), (4, 20.0)],
            selections: vec![[3, 1, 3, 1, 3, 1]],
            segments: vec![[1, 0, 0, 3, 0], [1, 1, 3, 6, 0], [1, 2, 6, 8, 2], [4, 0, 0, 1, 0]],
            decorations: vec![
                Decoration {
                    range: [1, 2, 1, 7],
                    class_name: "a".into(),
                    inline_class: "b".into(),
                    ..Decoration::default()
                },
                Decoration {
                    range: [1, 1, 4, 1],
                    after_class: "fold".into(),
                    ..Decoration::default()
                },
            ],
            ..Window::default()
        };
        let (lines, max_len) = build(&window, |n| {
            let text = if n == 1 { "ab cd ef" } else { "x" };
            (units(text), vec![2, 1 << 15, 8, 2 << 15])
        });
        assert_eq!(max_len, 8);
        let numbers: Vec<_> = lines.iter().map(|(line, _)| (line.n, line.continuation)).collect();
        assert_eq!(numbers, [(1, false), (1, true), (1, true), (4, false)]);
        let first = &lines[0].0;
        assert_eq!(lines[0].1, units("ab "));
        assert_eq!(first.spans, [(2, "mtk1".into(), String::new()), (3, "mtk2".into(), String::new())]);
        assert_eq!(first.overlays, [(1, 6, "cdr a".into(), 0, 0)]);
        assert_eq!(first.inline, [(1, 6, "b".into())]);
        // The ellipsis follows the last view line, which is indented.
        assert_eq!(lines[2].1, units("  ef"));
        assert_eq!(lines[2].0.inline, [(4, 4, "fold".into())]);
        assert_eq!(lines[2].0.spans, [(4, "mtk2".into(), String::new())]);
        assert_eq!(first.top_offset, 0.0);
        // The hidden cursor line highlights line 4, without a number.
        let last = &lines[3].0;
        assert!(last.current && last.current_exact && !last.active);
        assert_eq!(last.top_offset, 20.0);
    }
}
