//! Cursor moves over the view lines of wrapped text, as Monaco moves over
//! its view model.
//!
//! A cursor's view position follows from its model position, except at a
//! wrapping point: a move can leave it at the end of the view line before
//! ("row end"), which [`Outcome::row_end`] records.

use crate::cursor::{
    column_from_visible_column, visible_column_from_column, Command, CursorConfig, CursorState,
};
use crate::model::TextModel;
use crate::position::{Position, Selection};
use crate::view_model::Projection;

/// The view lines of a projection.
pub struct Rows<'a> {
    pub model: &'a TextModel,
    pub projection: &'a Projection,
}

/// A cursor after a move.
#[derive(Debug, Clone, Copy)]
pub struct Outcome {
    pub state: CursorState,
    pub row_end: bool,
}

impl crate::column_select::Lines for Rows<'_> {
    fn rows(&self) -> usize {
        self.count()
    }

    fn row_units(&self, line: usize) -> Vec<u16> {
        self.units(line)
    }

    fn row_start(&self, line: usize) -> usize {
        self.min_column(line)
    }
}

impl Rows<'_> {
    /// A view selection as a model one, and the position it shows at a
    /// row's end, if it does.
    pub fn model_selection(&self, view: Selection) -> (Selection, Option<Position>) {
        let anchor = self.model_position(view.anchor.line, view.anchor.column);
        let active = self.model_position(view.active.line, view.active.column);
        let at_end = view.active.column == self.max_column(view.active.line)
            && self.wraps_on(view.active.line);
        (Selection { anchor, active }, at_end.then_some(active))
    }

    fn count(&self) -> usize {
        self.projection.view_line_count()
    }

    fn model_line(&self, row: usize) -> usize {
        self.projection.segment(row, |_| 0).line
    }

    /// What a view line shows: its indentation and its part of the line.
    fn units(&self, row: usize) -> Vec<u16> {
        let model = self.model;
        let segment = self
            .projection
            .segment(row, |line| model.line_content_units(line).map_or(0, |text| text.len()));
        let text = model.line_content_units(segment.line).unwrap_or_default();
        let end = segment.end.min(text.len());
        let start = segment.start.min(end);
        let mut units = vec![u16::from(b' '); segment.indent];
        units.extend_from_slice(&text[start..end]);
        units
    }

    fn min_column(&self, row: usize) -> usize {
        self.projection.segment(row, |_| 0).indent + 1
    }

    fn max_column(&self, row: usize) -> usize {
        self.units(row).len() + 1
    }

    /// Whether a later view line shows more of this one's model line.
    fn wraps_on(&self, row: usize) -> bool {
        row < self.count() && self.model_line(row + 1) == self.model_line(row)
    }

    fn model_position(&self, row: usize, column: usize) -> Position {
        let (line, column) = self
            .projection
            .model_position(row, column.max(self.min_column(row)));
        Position::new(line, column)
    }

    /// The view position of a cursor at `position`.
    pub fn view_position(&self, position: Position, row_end: bool) -> (usize, usize) {
        let (row, column) = self.projection.view_position(position.line, position.column);
        if row_end && row > 1 && column == self.min_column(row) && self.wraps_on(row - 1) {
            return (row - 1, self.max_column(row - 1));
        }
        (row, column)
    }

    /// `getLineFirstNonWhitespaceColumn`: 0 when the view line is blank.
    fn first_non_blank(&self, row: usize) -> usize {
        self.units(row)
            .iter()
            .position(|&u| u != 32 && u != 9)
            .map_or(0, |i| i + 1)
    }

    fn outcome(&self, state: CursorState, row: usize, column: usize, select: bool, leftover: i64) -> Outcome {
        let position = self.model_position(row, column);
        Outcome {
            state: state.move_to(select, position.line, position.column, leftover),
            row_end: column == self.max_column(row) && self.wraps_on(row),
        }
    }

    /// `MoveOperations.vertical` over view lines: the row, column and
    /// leftover visible columns.
    fn vertical(&self, config: &CursorConfig, row: usize, column: usize, leftover: i64, new_row: i64) -> (usize, usize, i64) {
        let tab = config.tab_size;
        let visible = visible_column_from_column(&self.units(row), column, tab) + leftover;
        let count = self.count();
        let at_edge = if new_row < row as i64 {
            row == 1 && column == self.min_column(1)
        } else {
            row == count && column == self.max_column(count)
        };
        let (target, target_column) = if new_row < 1 {
            (1, self.min_column(1))
        } else if new_row > count as i64 {
            (count, self.max_column(count))
        } else {
            let target = new_row as usize;
            let column = column_from_visible_column(&self.units(target), visible, tab)
                .max(self.min_column(target));
            (target, column)
        };
        let leftover = if at_edge {
            0
        } else {
            visible - visible_column_from_column(&self.units(target), target_column, tab)
        };
        (target, target_column, leftover)
    }

    /// `moveDown` and `moveUp`: from the selection's end or start unless
    /// selecting.
    fn lines(&self, config: &CursorConfig, s: CursorState, row_ends: (bool, bool), select: bool, delta: i64) -> Outcome {
        let from = if s.has_selection() && !select {
            let range = s.selection().range();
            if delta > 0 { range.end } else { range.start }
        } else {
            s.position
        };
        let row_end = if from == s.position { row_ends.1 } else { row_ends.0 };
        let (row, column) = self.view_position(from, row_end);
        let mut moved = self.vertical(config, row, column, s.leftover, row as i64 + delta);
        if delta > 0 {
            // A move down that does not leave the row tries further down.
            let mut further = 0;
            while moved.0 <= row && further < 10 && row + further + 1 < self.count() {
                further += 1;
                moved = self.vertical(config, row + further, column, s.leftover, (row + further) as i64 + delta);
            }
        }
        let (target, target_column, leftover) = moved;
        self.outcome(s, target, target_column, select, leftover)
    }

    /// `_moveToLineStart`: to the view line's start, or from there to the
    /// model line's.
    fn home(&self, s: CursorState, row_end: bool, select: bool) -> Outcome {
        let (row, column) = self.view_position(s.position, row_end);
        let first = self.first_non_blank(row);
        if column != s.position.column && column != first {
            let min = self.min_column(row);
            let first = if first == 0 { min } else { first };
            let target = if column == first { min } else { first };
            return self.outcome(s, row, target, select, 0);
        }
        let line = s.position.line;
        let first = crate::cursor::first_non_whitespace_column(self.model, line).max(1);
        let target = if s.position.column == first { 1 } else { first };
        Outcome {
            state: s.move_to(select, line, target, 0),
            row_end: false,
        }
    }

    /// `_moveToLineEnd`, the mirror of [`Rows::home`].
    fn end(&self, s: CursorState, row_end: bool, select: bool) -> Outcome {
        let (row, column) = self.view_position(s.position, row_end);
        let line = s.position.line;
        let row_max = self.max_column(row);
        let line_max = crate::cursor::max_column(self.model, line);
        let last_row = row_max as i64 - column as i64 == line_max as i64 - s.position.column as i64;
        if column == row_max || last_row {
            return Outcome {
                state: s.move_to(select, line, line_max, 0),
                row_end: false,
            };
        }
        self.outcome(s, row, row_max, select, 0)
    }

    /// The moves that go by view lines; `None` for the ones that do not.
    pub fn run(
        &self,
        config: &CursorConfig,
        s: CursorState,
        row_ends: (bool, bool),
        command: Command,
        select: bool,
    ) -> Option<Outcome> {
        let page = config.page_size as i64;
        Some(match command {
            Command::Up => self.lines(config, s, row_ends, select, -1),
            Command::Down => self.lines(config, s, row_ends, select, 1),
            Command::PageUp => self.lines(config, s, row_ends, select, -page),
            Command::PageDown => self.lines(config, s, row_ends, select, page),
            Command::Home => self.home(s, row_ends.1, select),
            Command::End => self.end(s, row_ends.1, select),
            _ => return None,
        })
    }
}
