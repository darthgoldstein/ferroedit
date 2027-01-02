//! The mouse's decisions (`viewController.js`, `mouseHandler.js`,
//! `dragScrolling.js`, `dragAndDrop.js`): what a press starts, what a
//! drag selects, how fast it scrolls outside the editor, and where a
//! dragged selection lands.

use serde_json::{json, Value};

/// `(line, column)`.
pub type Pos = (i64, i64);
/// A selection from its anchor to its position:
/// `[line, column, line, column]`.
pub type Sel = [i64; 4];

/// The column the pointer is nearer to, among the one the caret hit
/// test answered and its neighbours on the view line: the x of each is
/// given (`_doHitTestContent`: a tie goes to the later column).
pub fn nearest_column(x: f64, column: i64, previous: Option<f64>, left: f64, next: Option<f64>) -> i64 {
    if (x - left).abs() < 1.0 {
        return column;
    }
    if let Some(previous) = previous.filter(|&previous| previous <= x && x <= left) {
        return if (x - previous).abs() < (left - x).abs() { column - 1 } else { column };
    }
    if let Some(next) = next.filter(|&next| left <= x && x <= next) {
        return if (x - left).abs() < (next - x).abs() { column } else { column + 1 };
    }
    column
}

/// The positions around a view zone after line `after`, and the one the
/// pointer means: above when it is in the zone's upper half
/// (`getZoneAtCoord`).
pub fn zone_positions(
    after: i64,
    line_count: i64,
    before_column: i64,
    upper_half: bool,
) -> (Option<Pos>, Option<Pos>, Pos) {
    let after = after.clamp(0, line_count);
    let before = (after > 0).then_some((after, before_column));
    let next = (after < line_count).then_some((after + 1, 1));
    let position = match (before, next) {
        (Some(before), Some(_)) if upper_half => before,
        (_, Some(next)) => next,
        (Some(before), None) => before,
        (None, None) => (1, 1),
    };
    (before, next, position)
}

/// `MouseTargetType`.
mod target_type {
    pub const UNKNOWN: i64 = 0;
    pub const GUTTER_GLYPH_MARGIN: i64 = 2;
    pub const GUTTER_LINE_NUMBERS: i64 = 3;
    pub const GUTTER_LINE_DECORATIONS: i64 = 4;
    pub const GUTTER_VIEW_ZONE: i64 = 5;
    pub const CONTENT_TEXT: i64 = 6;
    pub const CONTENT_EMPTY: i64 = 7;
    pub const CONTENT_VIEW_ZONE: i64 = 8;
    pub const CONTENT_WIDGET: i64 = 9;
    pub const SCROLLBAR: i64 = 11;
    pub const OVERLAY_WIDGET: i64 = 12;
}

/// What `getTargetAtClientPoint` answers for a point of the editor:
/// `{type, mouseColumn, position, range, detail}`, positions as
/// `[line, column]` and the range as four numbers.
///
/// `input` holds the point (`x` from the editor's left) with what the
/// view found there: `element` (`contentWidget`, `overlayWidget` or
/// `foreign`), or `target` and `line`, `column`; the view line's first
/// and last column (`viewStart`, `viewEnd`), the x of `column`
/// (`columnLeft`), the line's `lineWidth`, whether the point is below
/// every line (`afterLines`, with `lineCount` and `lastColumn`), the
/// layout, and for a view zone `zone: {after, beforeColumn, upperHalf}`.
pub fn target(input: &Value) -> Value {
    use target_type::*;
    let number = |key: &str| input.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    let int = |key: &str| number(key) as i64;
    let flag = |key: &str| input.get(key).and_then(Value::as_bool) == Some(true);
    let name = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or("");
    let x = number("x");
    let content_left = number("contentLeft");
    // `_getMouseColumn`: from the offset into the content.
    let offset = number("scrollLeft") + x - content_left;
    let from_x = if offset < 0.0 {
        1
    } else {
        (offset / number("charWidth").max(1.0) + 0.5).floor() as i64 + 1
    };
    // A position short of its view line's end gives its own visible
    // column there (`_getMouseColumn`). The margin answers with the
    // view line's very start.
    let row: Vec<u16> = name("rowText").encode_utf16().collect();
    let (row_start, row_indent) = (int("rowStart").max(1), int("rowIndent"));
    let column_of = |kind: i64, column: i64| {
        let view_column = match kind {
            CONTENT_TEXT | CONTENT_EMPTY => (column - row_start + row_indent + 1).max(1),
            _ => 1,
        } as usize;
        (view_column <= row.len()).then(|| {
            crate::cursor::visible_column_from_column(&row, view_column, int("tabSize").max(1) as usize) + 1
        })
    };
    let answer = |kind: i64, mouse_column: i64, position: Option<Pos>, range: Option<Sel>, detail: Value| {
        // Zones and widgets keep the pointer's own column.
        let mouse_column = match position {
            Some(position) if matches!(kind, GUTTER_GLYPH_MARGIN | GUTTER_LINE_NUMBERS
                | GUTTER_LINE_DECORATIONS | CONTENT_TEXT | CONTENT_EMPTY)
                && position.0 == int("line") =>
            {
                column_of(kind, position.1).unwrap_or(mouse_column)
            }
            _ => mouse_column,
        };
        json!({
            "type": kind,
            "mouseColumn": mouse_column,
            "position": position.map(|(line, column)| json!([line, column])),
            "range": range,
            "detail": detail,
        })
    };
    let at = |position: Pos| Some([position.0, position.1, position.0, position.1]);
    match name("element") {
        "contentWidget" => return answer(CONTENT_WIDGET, from_x, None, None, Value::Null),
        "overlayWidget" => return answer(OVERLAY_WIDGET, from_x, None, None, Value::Null),
        _ => {}
    }
    let (line, column) = (int("line"), int("column"));
    // The minimap and the scrollbar with its overview ruler answer as
    // the scrollbar, at the end of the view line there.
    let minimap = number("minimapWidth") > 0.0
        && x >= number("minimapLeft")
        && x < number("minimapLeft") + number("minimapWidth");
    let scrollbar = number("verticalScrollbarWidth") > 0.0
        && x >= number("width") - number("verticalScrollbarWidth");
    let on_scrollbar = || {
        let position = (int("scrollbarLine"), int("scrollbarColumn"));
        answer(SCROLLBAR, from_x, Some(position), at(position), Value::Null)
    };
    // The minimap and the scrollbars themselves come before the view
    // zones (`_hitTestScrollbarSlider`); what else lies over the
    // scrollbar, like the overview ruler, comes after the cursor
    // (`_hitTestScrollbar`).
    if minimap || name("element") == "scrollbar" {
        return on_scrollbar();
    }
    if name("element") == "foreign" {
        return answer(UNKNOWN, from_x, None, None, Value::Null);
    }
    let target = name("target");
    if target == "contentViewZone" || target == "gutterViewZone" {
        let zone = &input["zone"];
        let after = zone["after"].as_i64().unwrap_or(0);
        let (before, next, position) = match zone["wrapColumn"].as_i64() {
            // Inside a wrapped line both sides are the wrapping point.
            Some(column) => (Some((after, column)), Some((after, column)), (after, column)),
            None => zone_positions(
                after,
                int("lineCount"),
                zone["beforeColumn"].as_i64().unwrap_or(1),
                zone["upperHalf"].as_bool().unwrap_or(false),
            ),
        };
        let pair = |position: Option<Pos>| position.map(|(line, column)| json!([line, column]));
        let kind = if target == "contentViewZone" { CONTENT_VIEW_ZONE } else { GUTTER_VIEW_ZONE };
        let detail = json!({
            "positionBefore": pair(before),
            "positionAfter": pair(next),
            "position": pair(Some(position)),
            "afterLineNumber": after.clamp(1, int("lineCount").max(1)),
        });
        return answer(kind, from_x, Some(position), at(position), detail);
    }
    // A pointer over a painted cursor means the cursor's position
    // (`_hitTestViewCursor`).
    let y = number("y");
    let cursor = input["cursors"].as_array().into_iter().flatten().find(|cursor| {
        let part = |key: &str| cursor[key].as_f64().unwrap_or(0.0);
        x >= content_left
            && x >= part("x")
            && x <= part("x") + part("width")
            && y >= part("y")
            && y <= part("y") + part("height")
    });
    if let Some(cursor) = cursor.filter(|_| x >= content_left) {
        let position = (cursor["line"].as_i64().unwrap_or(1), cursor["column"].as_i64().unwrap_or(1));
        let detail = json!({ "mightBeForeignElement": false, "injectedText": null });
        return answer(CONTENT_TEXT, from_x, Some(position), at(position), detail);
    }
    if scrollbar {
        return on_scrollbar();
    }
    let after_lines = flag("afterLines");
    let end_of_text = (int("lineCount"), int("lastColumn"));
    // The margin (`_hitTestMargin`): the whole view line, and the part
    // of the margin by its offset.
    if x < content_left && x >= number("glyphMarginLeft") {
        let (position, range) = if after_lines {
            (end_of_text, at(end_of_text))
        } else {
            let start = (line, int("viewStart"));
            (start, Some([line, start.1, line, int("viewEnd")]))
        };
        let mut detail = json!({
            "isAfterLines": after_lines,
            "glyphMarginLeft": number_value(number("glyphMarginLeft")),
            "glyphMarginWidth": number_value(number("glyphMarginWidth")),
            "lineNumbersWidth": number_value(number("lineNumbersWidth")),
            "offsetX": number_value(x.abs()),
        });
        let mut offset = x - number("glyphMarginLeft");
        let kind = if offset <= number("glyphMarginWidth") {
            let lane = (offset / number("lineHeight").max(1.0)).floor() as usize;
            if let Some(lane) = input["glyphLanes"].get(lane) {
                detail["glyphMarginLane"] = lane.clone();
            }
            GUTTER_GLYPH_MARGIN
        } else {
            offset -= number("glyphMarginWidth");
            if offset <= number("lineNumbersWidth") {
                GUTTER_LINE_NUMBERS
            } else {
                GUTTER_LINE_DECORATIONS
            }
        };
        return answer(kind, from_x, Some(position), range, detail);
    }
    if after_lines {
        let detail = json!({ "isAfterLines": true });
        return answer(CONTENT_EMPTY, from_x, Some(end_of_text), at(end_of_text), detail);
    }
    // A view line's width is a whole number of pixels (`offsetWidth`).
    let past_text = offset - (number("lineWidth").max(0.0) + 0.5).floor();
    if past_text >= 0.0 || target == "contentEmpty" {
        let position = (line, column);
        let detail = json!({
            "isAfterLines": false,
            "horizontalDistanceToText": number_value(past_text.max(0.0)),
        });
        return answer(CONTENT_EMPTY, from_x, Some(position), at(position), detail);
    }
    // Over text: the character under the pointer is the range.
    let mut range = [line, column, line, column];
    if let Some(left) = input.get("columnLeft").and_then(Value::as_f64) {
        if (x - left).abs() >= 1.0 {
            if x > left && column < int("viewEnd") {
                range[3] = column + 1;
            } else if x < left && column > int("viewStart") {
                range[1] = column - 1;
            }
        }
    }
    let detail = json!({ "mightBeForeignElement": false, "injectedText": null });
    answer(CONTENT_TEXT, from_x, Some((line, column)), Some(range), detail)
}

/// A number as JavaScript writes it: whole values without a fraction.
fn number_value(value: f64) -> Value {
    if value.fract() == 0.0 {
        json!(value as i64)
    } else {
        json!(value)
    }
}
/// What a left button going down starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// The editor takes the press and selects nothing.
    Nothing,
    /// A drag over the line numbers, selecting whole lines.
    Lines,
    /// A drag of the selection under the mouse.
    DragText,
    /// A drag of `count` clicks: 2 by words, 3 by lines, 4 everything.
    Clicks(u32),
    /// Another cursor.
    AddCursor,
    /// A plain selection drag, from the primary selection's start when
    /// `extend`.
    Select { extend: bool },
    /// A column selection drag.
    ColumnSelect,
}

/// What is under the pointer and held down at a left press.
#[derive(Debug, Clone, Copy, Default)]
pub struct Down<'a> {
    /// The hit test's target.
    pub target: &'a str,
    pub glyph_margin: bool,
    pub select_on_line_numbers: bool,
    /// The click count.
    pub detail: u32,
    pub shift: bool,
    /// The multi-cursor modifier is held.
    pub multi: bool,
    /// The press makes a column selection ([`selects_columns`]).
    pub column: bool,
    /// Another of Ctrl, Alt and Meta is held beside the multi-cursor one.
    pub other_modifier: bool,
    /// The press is inside a non-empty selection that may be dragged.
    pub can_drag_text: bool,
}

pub fn press(down: Down<'_>) -> Press {
    if down.target == "gutterLineDecorations" {
        return Press::Nothing;
    }
    if down.target == "margin" {
        return if down.glyph_margin || !down.select_on_line_numbers {
            Press::Nothing
        } else {
            Press::Lines
        };
    }
    let detail = down.detail.max(1);
    if down.can_drag_text && detail < 2 && down.target == "contentText" {
        Press::DragText
    } else if detail >= 2 {
        Press::Clicks(detail)
    } else if down.column {
        Press::ColumnSelect
    } else if down.multi && down.other_modifier {
        Press::Nothing
    } else if down.multi && !down.shift {
        Press::AddCursor
    } else {
        Press::Select { extend: down.shift }
    }
}

/// The drag under way.
#[derive(Debug, Clone, Copy, Default)]
pub struct Drag {
    pub count: u32,
    /// The line a drag by lines started on.
    pub anchor_line: Option<i64>,
    pub anchor: Pos,
    /// A drag by words keeps the first word: `(line, start, end)`.
    pub word: Option<(i64, i64, i64)>,
    /// The drag moves the last cursor only.
    pub multi: bool,
}

/// `ViewController.dispatchMouse` for one click in the text: whether it
/// selects columns. `extending` is Shift at the press, and any later
/// move of a drag.
pub fn selects_columns(
    extending: bool,
    alt: bool,
    shift: bool,
    multi: bool,
    other_modifier: bool,
    column_selection: bool,
) -> bool {
    if multi {
        !other_modifier && shift
    } else {
        extending && (alt || column_selection)
    }
}

/// `ViewController.dispatchMouse`: the selection a drag to `to` makes.
/// `word` is the word at `to` as `(start, end)` columns; `lines` is
/// the line count and `max_column` gives a line's.
pub fn drag_selection(
    drag: Drag,
    to: Pos,
    word: Option<(i64, i64)>,
    lines: i64,
    max_column: impl Fn(i64) -> i64,
) -> Sel {
    if drag.count >= 4 {
        return [1, 1, lines, max_column(lines)];
    }
    if let Some(anchor_line) = drag.anchor_line {
        return if to.0 >= anchor_line {
            let end = lines.min(to.0 + 1);
            let column = if end == to.0 { max_column(end) } else { 1 };
            [anchor_line, 1, end, column]
        } else {
            let start = lines.min(anchor_line + 1);
            let column = if start == anchor_line { max_column(start) } else { 1 };
            [start, column, to.0, 1]
        };
    }
    if let (2, Some((line, start, end))) = (drag.count, drag.word) {
        let (word_start, word_end) = word.unwrap_or((to.1, to.1));
        return if to.0 > line || (to.0 == line && word_start >= start) {
            [line, start, to.0, word_end]
        } else {
            [line, end, to.0, word_start]
        };
    }
    [drag.anchor.0, drag.anchor.1, to.0, to.1]
}

/// How far a drag held `outside` pixels past an edge scrolls in
/// `elapsed` ms. `unit` is a line's height or a character's width and
/// `viewport` the editor's size across that edge; `rate` is 1
/// vertically and 0.5 sideways.
pub fn drag_scroll_pixels(outside: f64, unit: f64, viewport: f64, elapsed: f64, rate: f64) -> f64 {
    let in_view = viewport / unit;
    let past = outside / unit;
    let speed = if past <= 1.5 {
        (in_view * (1.0 + past)).max(30.0)
    } else if past <= 3.0 {
        (in_view * (2.0 + past)).max(60.0)
    } else {
        (in_view * (7.0 + past)).max(200.0)
    };
    speed * (elapsed / 1000.0) * unit * rate
}

/// The side of the content a point is past, and by how far.
pub fn outside(
    x: f64,
    y: f64,
    height: f64,
    content_left: f64,
    content_right: f64,
) -> Option<(&'static str, f64)> {
    if y < 0.0 {
        Some(("above", -y))
    } else if y > height {
        Some(("below", y - height))
    } else if x <= content_left {
        Some(("left", content_left - x))
    } else if x >= content_right {
        Some(("right", x - content_right))
    } else {
        None
    }
}

/// Where the dragged selection `from` (start then end) goes when
/// dropped at `drop`, moving or copying it; `None` when the drop
/// changes nothing.
pub fn dropped(from: Sel, drop: Pos, copy: bool) -> Option<Sel> {
    let [start_line, start_column, end_line, end_column] = from;
    let (line, column) = drop;
    let contains = (line > start_line || (line == start_line && column >= start_column))
        && (line < end_line || (line == end_line && column <= end_column));
    let beside = drop == (start_line, start_column) || drop == (end_line, end_column);
    if contains && !(copy && beside) {
        return None;
    }
    let lines = end_line - start_line;
    let one_line = lines == 0;
    // The end column after moving to `column`.
    let shifted = if one_line { column + end_column - start_column } else { end_column };
    Some(if copy {
        [line, column, lines + line, shifted]
    } else if line > end_line {
        [line - lines, column, line, shifted]
    } else if line < end_line {
        [line, column, line + lines, shifted]
    } else if end_column <= column {
        let end = if one_line { column } else { end_column };
        [line - lines, column - end_column + start_column, line, end]
    } else {
        [line - lines, column, line, column + end_column - start_column]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presses() {
        let down = Down {
            target: "contentText",
            select_on_line_numbers: true,
            detail: 1,
            ..Default::default()
        };
        assert_eq!(press(down), Press::Select { extend: false });
        assert_eq!(press(Down { can_drag_text: true, ..down }), Press::DragText);
        assert_eq!(press(Down { detail: 5, can_drag_text: true, ..down }), Press::Clicks(5));
        assert_eq!(press(Down { multi: true, ..down }), Press::AddCursor);
        assert_eq!(press(Down { target: "margin", ..down }), Press::Lines);
        assert_eq!(press(Down { target: "margin", glyph_margin: true, ..down }), Press::Nothing);
    }

    #[test]
    fn a_tie_between_columns_goes_to_the_later_one() {
        assert_eq!(nearest_column(150.0, 8, Some(138.0), 146.0, Some(154.0)), 9);
        assert_eq!(nearest_column(149.0, 8, Some(138.0), 146.0, Some(154.0)), 8);
        assert_eq!(nearest_column(142.0, 8, Some(138.0), 146.0, None), 8);
        assert_eq!(zone_positions(0, 5, 1, true), (None, Some((1, 1)), (1, 1)));
        assert_eq!(zone_positions(2, 5, 7, true).2, (2, 7));
        assert_eq!(zone_positions(2, 5, 7, false).2, (3, 1));
        assert_eq!(zone_positions(5, 5, 7, false).2, (5, 7));
    }

    #[test]
    fn drags_and_drops() {
        let width = |_| 10;
        let lines = Drag { count: 1, anchor_line: Some(3), ..Default::default() };
        assert_eq!(drag_selection(lines, (4, 2), None, 9, width), [3, 1, 5, 1]);
        assert_eq!(drag_selection(lines, (9, 2), None, 9, width), [3, 1, 9, 10]);
        assert_eq!(drag_selection(lines, (1, 2), None, 9, width), [4, 1, 1, 1]);
        let word = Drag { count: 2, word: Some((2, 3, 6)), ..Default::default() };
        assert_eq!(drag_selection(word, (1, 2), Some((1, 4)), 9, width), [2, 6, 1, 1]);
        assert_eq!(dropped([1, 2, 1, 5], (1, 3), false), None);
        assert_eq!(dropped([1, 2, 1, 5], (1, 9), false), Some([1, 6, 1, 9]));
        assert_eq!(dropped([1, 2, 1, 5], (1, 5), true), Some([1, 5, 1, 8]));
        assert_eq!(dropped([1, 2, 3, 5], (6, 1), false), Some([4, 1, 6, 5]));
        assert_eq!(drag_scroll_pixels(9.0, 18.0, 180.0, 1000.0, 1.0), 30.0 * 18.0);
        assert_eq!(outside(5.0, -2.0, 100.0, 40.0, 300.0), Some(("above", 2.0)));
        assert_eq!(outside(50.0, 50.0, 100.0, 40.0, 300.0), None);
    }
}
