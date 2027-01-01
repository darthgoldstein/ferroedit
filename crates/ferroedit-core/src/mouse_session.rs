//! The mouse's decisions (`viewController.js`, `mouseHandler.js`,
//! `dragScrolling.js`, `dragAndDrop.js`): what a press starts, what a
//! drag selects, how fast it scrolls outside the editor, and where a
//! dragged selection lands.

/// `(line, column)`.
pub type Pos = (i64, i64);
/// A selection from its anchor to its position:
/// `[line, column, line, column]`.
pub type Sel = [i64; 4];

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
