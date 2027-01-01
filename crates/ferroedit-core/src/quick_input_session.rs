//! The quick input's behaviour (`quickInputController.js`, the list
//! and `quickInputActions.js`): the value and its selection, the active
//! row and the scroll, what the keys do, and the command history. The
//! providers' rows and what accepting one does stay with the caller.

use crate::quick_access::focus_index;

/// A row as the list lays it out.
#[derive(Debug, Clone, Copy)]
pub struct Row {
    pub height: i64,
    /// A separator label starts a section here.
    pub separator: bool,
}

/// What a key in the input asks for. `Pass` leaves it to the input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Pass,
    Handled,
    Accept,
    AcceptInBackground,
    Hide,
    /// Move the focus: a `focus` argument.
    Focus(&'static str),
}

/// What became of a focus move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moved {
    /// Another row is active now.
    pub moved: bool,
    /// The input is to be focused again.
    pub refocus: bool,
}

/// One open quick input.
#[derive(Debug)]
pub struct QuickInput {
    /// A quick pick, with a list; else an input box.
    pick: bool,
    value: String,
    selection: (usize, usize),
    cursor_at_end: bool,
    hide_active_descendant: bool,
    /// Bumped whenever the widget is to apply the value and selection.
    session: u32,
    rows: Vec<Row>,
    active: i64,
    scroll_top: i64,
}

/// `QuickInputList`'s height: the content's, capped at 40% of the
/// editor's in 44px units plus 6.
fn cap(editor_height: f64) -> i64 {
    (editor_height * 0.4 / 44.0).floor() as i64 * 44 + 6
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

impl QuickInput {
    /// `select_from` is where the selection to the end starts.
    pub fn new(pick: bool, value: &str, select_from: usize, session: u32) -> QuickInput {
        QuickInput {
            pick,
            value: value.to_string(),
            selection: (select_from, units(value)),
            cursor_at_end: true,
            hide_active_descendant: false,
            session,
            rows: Vec::new(),
            active: -1,
            scroll_top: 0,
        }
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn selection(&self) -> (usize, usize) {
        self.selection
    }

    pub fn session(&self) -> u32 {
        self.session
    }

    pub fn active(&self) -> i64 {
        self.active
    }

    pub fn scroll_top(&self) -> i64 {
        self.scroll_top
    }

    pub fn hides_active_descendant(&self) -> bool {
        self.hide_active_descendant
    }

    pub fn hide_active_descendant(&mut self) {
        self.hide_active_descendant = true;
    }

    /// The user's typing.
    pub fn typed(&mut self, value: &str) {
        self.value = value.to_string();
        self.cursor_at_end = true;
    }

    /// `show` for the provider already shown: a value more specific
    /// than its prefix replaces the current one unless that is to be
    /// preserved, and the part after the prefix is selected. Whether
    /// the value was replaced.
    pub fn show_again(&mut self, value: &str, prefix: &str, preserve: bool, session: u32) -> bool {
        let replaced = value != prefix && !preserve;
        if replaced {
            self.value = value.to_string();
        }
        let end = units(&self.value);
        self.selection = (if preserve { end } else { units(prefix) }, end);
        self.session = session;
        replaced
    }

    pub fn set_rows(&mut self, rows: Vec<Row>) {
        self.rows = rows;
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn remove_row(&mut self, index: usize) {
        if index < self.rows.len() {
            self.rows.remove(index);
        }
        self.active = -1;
        self.hide_active_descendant = true;
    }

    pub fn list_height(&self, editor_height: f64) -> i64 {
        let content: i64 = self.rows.iter().map(|row| row.height).sum();
        content.min(cap(editor_height))
    }

    /// Makes `index` the active row (-1 for none) and scrolls to it.
    pub fn set_active(&mut self, index: i64, editor_height: f64) {
        self.active = index;
        self.hide_active_descendant = false;
        let Ok(index) = usize::try_from(index) else {
            self.scroll_top = 0;
            return;
        };
        let list = self.list_height(editor_height);
        let top: i64 = self.rows.iter().take(index).map(|row| row.height).sum();
        let bottom = top + self.rows.get(index).map_or(0, |row| row.height);
        if top < self.scroll_top {
            self.scroll_top = top;
        } else if bottom > self.scroll_top + list {
            self.scroll_top = bottom - list;
        }
    }

    /// The active row after the rows changed: `first`, `none`, `keep`
    /// the same place, or the row `at` (`at` may be -1, for none).
    pub fn activate(&mut self, how: &str, at: i64, editor_height: f64) {
        let last = self.rows.len() as i64 - 1;
        let active = match how {
            _ if self.rows.is_empty() => -1,
            "keep" => self.active.max(0).min(last),
            "at" => at.min(last),
            "none" => -1,
            _ => 0,
        };
        self.set_active(active, editor_height);
    }

    /// `QuickInputList.focus`.
    pub fn focus(&mut self, what: &str, editor_height: f64) -> Moved {
        let mut out = Moved { moved: false, refocus: false };
        if self.rows.is_empty() {
            return out;
        }
        let page = (self.list_height(editor_height) / 22 - 1).max(1) as usize;
        let separators: Vec<bool> = self.rows.iter().map(|row| row.separator).collect();
        let index = focus_index(self.rows.len(), self.active, what, &separators, page);
        if index >= 0 && index != self.active {
            self.set_active(index, editor_height);
            out.moved = true;
        } else if index == self.active && (what == "nextSeparator" || what == "previousSeparator") {
            self.hide_active_descendant = true;
        }
        if what == "previousSeparator" && index == 0 {
            self.hide_active_descendant = true;
        } else if index == self.active && (what == "next" || what == "previous") {
            out.refocus = true;
        }
        out
    }

    /// A key in the input (`quickInputActions.js`). `background` is
    /// whether the provider can accept without closing.
    #[allow(clippy::too_many_arguments)]
    pub fn key(
        &mut self,
        key: &str,
        ctrl: bool,
        alt: bool,
        meta: bool,
        is_mac: bool,
        background: bool,
        session: u32,
    ) -> Key {
        if (ctrl || meta) && key.eq_ignore_ascii_case("a") {
            self.hide_active_descendant = true;
            self.selection = (0, units(&self.value));
            self.session = session;
            return Key::Handled;
        }
        match key {
            "Enter" => Key::Accept,
            "Escape" => Key::Hide,
            "ArrowRight" => {
                if self.cursor_at_end && background && self.pick {
                    return Key::AcceptInBackground;
                }
                self.cursor_at_end = true;
                Key::Pass
            }
            // Ctrl is the modifier for these two on every platform.
            "Home" if ctrl => Key::Focus("first"),
            "End" if ctrl => Key::Focus("last"),
            "ArrowLeft" | "Home" => {
                self.cursor_at_end = false;
                Key::Pass
            }
            "End" => {
                self.cursor_at_end = true;
                Key::Pass
            }
            "ArrowDown" | "ArrowUp" | "PageDown" | "PageUp" if !self.pick => Key::Pass,
            "ArrowDown" | "ArrowUp" => {
                let separator = if is_mac { meta } else { alt };
                Key::Focus(match (key == "ArrowDown", separator) {
                    (true, true) => "nextSeparator",
                    (false, true) => "previousSeparator",
                    (true, false) => "next",
                    (false, false) => "previous",
                })
            }
            "PageDown" => Key::Focus("nextPage"),
            "PageUp" => Key::Focus("previousPage"),
            _ => Key::Pass,
        }
    }
}

/// `CommandsHistory`: the 50 commands last used, each with when.
#[derive(Debug, Default)]
pub struct CommandHistory {
    used: Vec<(String, u64)>,
    counter: u64,
}

impl CommandHistory {
    const LIMIT: usize = 50;

    pub fn record(&mut self, id: &str) {
        self.counter += 1;
        match self.used.iter_mut().find(|(known, _)| known == id) {
            Some(entry) => entry.1 = self.counter,
            None => self.used.push((id.to_string(), self.counter)),
        }
        if self.used.len() > Self::LIMIT {
            let oldest = self.used.iter().enumerate().min_by_key(|(_, (_, at))| *at);
            if let Some(index) = oldest.map(|(index, _)| index) {
                self.used.remove(index);
            }
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.used.retain(|(known, _)| known != id);
    }

    /// `(id, when)`, in the order the commands first appeared.
    pub fn entries(&self) -> &[(String, u64)] {
        &self.used
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(rows: usize) -> QuickInput {
        let mut input = QuickInput::new(true, ">ab", 1, 1);
        input.set_rows((0..rows).map(|i| Row { height: 22, separator: i == 2 }).collect());
        input.activate("first", -1, 300.0);
        input
    }

    #[test]
    fn focus_scrolls_and_keys() {
        let mut quick = input(20);
        // 300px editor: two 44px units and 6.
        assert_eq!(quick.list_height(300.0), 94);
        assert_eq!(quick.focus("next", 300.0), Moved { moved: true, refocus: true });
        assert!(quick.focus("last", 300.0).moved);
        assert_eq!((quick.active(), quick.scroll_top()), (19, 20 * 22 - 94));
        assert!(quick.focus("first", 300.0).moved);
        assert_eq!(quick.scroll_top(), 0);
        assert_eq!(quick.focus("previousSeparator", 300.0).refocus, false);
        assert_eq!(quick.key("Home", true, false, false, false, false, 2), Key::Focus("first"));
        assert_eq!(quick.key("End", true, false, false, false, false, 2), Key::Focus("last"));
        assert_eq!(quick.key("ArrowDown", false, true, false, false, false, 2), Key::Focus("nextSeparator"));
        assert_eq!(quick.key("ArrowRight", false, false, false, false, true, 2), Key::AcceptInBackground);
        assert_eq!(quick.key("ArrowLeft", false, false, false, false, true, 2), Key::Pass);
        assert_eq!(quick.key("ArrowRight", false, false, false, false, true, 2), Key::Pass);
        assert_eq!(quick.key("a", true, false, false, false, false, 7), Key::Handled);
        assert_eq!((quick.selection(), quick.session()), ((0, 3), 7));
        quick.remove_row(0);
        assert_eq!((quick.row_count(), quick.active()), (19, -1));
        quick.activate("keep", -1, 300.0);
        assert_eq!(quick.active(), 0);
    }

    #[test]
    fn show_again_and_history() {
        let mut quick = input(0);
        assert!(!quick.show_again(":", ":", false, 2));
        assert_eq!(quick.selection(), (1, 3));
        assert!(quick.show_again(">xyz", ">", false, 3));
        assert_eq!((quick.value(), quick.selection()), (">xyz", (1, 4)));
        let mut history = CommandHistory::default();
        for i in 0..51 {
            history.record(&i.to_string());
        }
        history.record("1");
        assert_eq!(history.entries().len(), 50);
        assert_eq!(history.entries()[0], ("1".to_string(), 52));
        history.remove("1");
        assert_eq!(history.entries().len(), 49);
    }
}
