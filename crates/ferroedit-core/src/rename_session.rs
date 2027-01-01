//! One editor's rename input (`renameWidget.ts`) and linked editing
//! requests (`linkedEditing.js`). The host keeps the providers, their
//! tokens, the promise the input resolves and the decorations.

use serde_json::{json, Value};

use crate::rename::{
    accept_cancels, candidate_focus, candidate_list_height, candidate_list_width,
    filter_candidates, input_selection, input_size, label_font_size, position_preference, Range4,
};

/// The button beside the input, for providers of new names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Button {
    #[default]
    Hidden,
    /// Asks for names.
    Sparkle,
    /// Stops asking.
    Stop,
}

impl Button {
    fn name(self) -> &'static str {
        match self {
            Button::Hidden => "hidden",
            Button::Sparkle => "sparkle",
            Button::Stop => "stop",
        }
    }
}

/// A suggested name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    pub ai: bool,
}

/// What a key in the input does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameKey {
    Accept,
    Cancel,
    Next,
    Previous,
    /// The caret moved, so no more names are awaited.
    Caret,
}

/// Where the input goes, from what the host measured.
#[derive(Clone, Debug, Default)]
pub struct RenameFrame {
    /// The rename range's start, relative to the editor.
    pub anchor: (f64, f64),
    /// The range's top below the first visible line's, when there is a
    /// range.
    pub line_top: Option<f64>,
    pub line_height: f64,
    /// The editor's place in the page and its width.
    pub root: (f64, f64, f64),
    pub window: (f64, f64),
    pub font_family: Option<String>,
    pub font_size: f64,
    pub letter_spacing: f64,
    pub mac: bool,
}

#[derive(Default)]
pub struct Rename {
    session: u32,
    pub visible: bool,
    range: Option<Range4>,
    current_name: String,
    pub value: String,
    pub selection: (i64, i64),
    size: f64,
    label_font_size: f64,
    pub candidates: Vec<Candidate>,
    pub focused: i64,
    list: Option<(f64, f64)>,
    available_height: f64,
    minimum_width: f64,
    space_above: f64,
    space_below: f64,
    button: Button,
    asks: bool,
    shown: Vec<String>,
    widget_created: bool,
}

impl Rename {
    pub fn new() -> Rename {
        Rename { focused: -1, ..Rename::default() }
    }

    /// `getInput`: a new session over `range`. `asks` says whether
    /// there are providers of new names.
    pub fn open(
        &mut self,
        range: Range4,
        current_name: &str,
        selection: Range4,
        font_size: f64,
        asks: bool,
    ) -> u32 {
        self.session += 1;
        self.visible = true;
        self.range = Some(range);
        self.current_name = current_name.to_string();
        self.value = current_name.to_string();
        self.selection = input_selection(range, current_name, selection);
        self.size = input_size(range);
        self.label_font_size = label_font_size(font_size);
        self.candidates.clear();
        self.focused = -1;
        self.shown.clear();
        self.asks = asks;
        self.button = if asks { Button::Sparkle } else { Button::Hidden };
        self.session
    }

    pub fn is_open(&self, session: u32) -> bool {
        self.visible && self.session == session
    }

    pub fn range_start(&self) -> Option<(i64, i64)> {
        self.range.map(|range| (range[0], range[1]))
    }

    /// The input closed.
    pub fn close(&mut self) {
        self.visible = false;
        self.candidates.clear();
        self.focused = -1;
        self.list = Some((0.0, 0.0));
        self.shown.clear();
    }

    /// Typing or clicking in the input leaves the candidates.
    pub fn edit(&mut self, value: Option<&str>) {
        self.focused = -1;
        if let Some(value) = value {
            self.value = value.to_string();
        }
    }

    pub fn key(
        &self,
        key: &str,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
        mac: bool,
    ) -> Option<RenameKey> {
        let modifier = if mac { meta && !ctrl } else { ctrl && !meta };
        let plain = !ctrl && !meta && !alt;
        match key {
            "Enter" if modifier => Some(RenameKey::Accept),
            "Enter" if plain && !shift => Some(RenameKey::Accept),
            "Escape" => Some(RenameKey::Cancel),
            "ArrowDown" if plain => Some(RenameKey::Next),
            "ArrowUp" if plain => Some(RenameKey::Previous),
            "ArrowLeft" | "ArrowRight" => Some(RenameKey::Caret),
            _ => None,
        }
    }

    /// Moves through the candidates; false when the input is closed.
    pub fn focus(&mut self, next: bool) -> bool {
        if !self.visible {
            return false;
        }
        let (focused, restore) =
            candidate_focus(self.focused, self.candidates.len() as i64, next);
        self.focused = focused;
        self.value = match usize::try_from(focused).ok().and_then(|i| self.candidates.get(i)) {
            Some(candidate) if !restore => candidate.name.clone(),
            _ => self.current_name.clone(),
        };
        true
    }

    /// The mouse went over, or down on, a candidate.
    pub fn point(&mut self, index: usize, fill: bool) {
        self.focused = index as i64;
        if fill {
            if let Some(candidate) = self.candidates.get(index) {
                self.value = candidate.name.clone();
            }
        }
    }

    /// The new name to apply, or `None` when accepting cancels.
    pub fn accept(&self) -> Option<String> {
        let focused = usize::try_from(self.focused).ok().and_then(|i| self.candidates.get(i));
        let name = focused.map_or(&self.value, |candidate| &candidate.name);
        (!accept_cancels(&self.current_name, name)).then(|| name.clone())
    }

    /// The button: true when names are to be asked for, false when
    /// the asking stops.
    pub fn press(&mut self) -> bool {
        let stops = self.button == Button::Stop;
        self.button = if stops { Button::Sparkle } else { Button::Stop };
        !stops
    }

    /// No provider took the request.
    pub fn unasked(&mut self) {
        self.button = Button::Sparkle;
    }

    /// `_updateRenameCandidates`: new names, sized by the room the
    /// last placing left. Answers how many were added.
    pub fn add(&mut self, names: Vec<Candidate>, line_height: f64, char_width: f64) -> usize {
        if !self.visible {
            return 0;
        }
        self.button = Button::Sparkle;
        let listed: Vec<String> = names.iter().map(|c| c.name.clone()).collect();
        let kept = filter_candidates(&listed, &self.value, &self.current_name, &self.shown);
        for &index in &kept {
            self.shown.push(names[index].name.clone());
            self.candidates.push(names[index].clone());
        }
        if !kept.is_empty() {
            let lengths: Vec<i64> =
                self.candidates.iter().map(|c| c.name.encode_utf16().count() as i64).collect();
            self.list = Some((
                candidate_list_height(lengths.len() as i64, self.available_height, line_height),
                candidate_list_width(&lengths, self.minimum_width, char_width),
            ));
        }
        kept.len()
    }

    /// The view placed the input: the height and least width a list
    /// may have from the next frame on.
    pub fn room(&self, below: bool, label_height: f64, input_height: f64) -> f64 {
        let total = if below { self.space_below } else { self.space_above };
        total - label_height - input_height
    }

    pub fn set_room(&mut self, available_height: f64, minimum_width: f64) {
        self.available_height = available_height;
        self.minimum_width = minimum_width;
    }

    /// What the widget draws, or `None` when there is nothing to draw
    /// and there never was.
    pub fn view(&mut self, frame: &RenameFrame) -> Option<Value> {
        if !self.visible && !self.widget_created {
            return None;
        }
        self.widget_created = true;
        let (root_left, root_top, root_width) = frame.root;
        let mut preference = [2, 1];
        if let Some(line_top) = frame.line_top {
            self.space_above = line_top + root_top;
            self.space_below = frame.window.1 - self.space_above;
            preference = position_preference(self.space_below, frame.line_height);
        }
        let enter = if frame.mac { "⌘Enter" } else { "Ctrl+Enter" };
        let candidates: Vec<Value> = self
            .candidates
            .iter()
            .map(|c| json!({ "name": c.name, "ai": c.ai }))
            .collect();
        let mut view = json!({
            "visible": self.visible,
            "session": self.session,
            "value": self.value,
            "selectionStart": self.selection.0,
            "selectionEnd": self.selection.1,
            "size": self.size,
            "preview": false,
            "label": format!("Enter to Rename, {enter} to Preview"),
            "labelFontSize": self.label_font_size,
            "fontSize": frame.font_size,
            "lineHeight": frame.line_height,
            "letterSpacing": frame.letter_spacing,
            "button": self.button.name(),
            "candidates": candidates,
            "focusedCandidate": self.focused,
            "listHeight": self.list.map(|list| list.0),
            "listWidth": self.list.map(|list| list.1),
            "anchorLeft": frame.anchor.0,
            "anchorTop": frame.anchor.1,
            "preference": preference,
            "rootPageLeft": root_left,
            "rootPageTop": root_top,
            "rootWidth": root_width,
            "windowWidth": frame.window.0,
            "windowHeight": frame.window.1,
            "background": "var(--vscode-editorWidget-background)",
            "shadow": "var(--vscode-widget-shadow)",
            "border": "var(--vscode-widget-border)",
            "foreground": "var(--vscode-input-foreground)",
            "inputBackground": "var(--vscode-input-background)",
            "inputBorder": "var(--vscode-input-border)",
        });
        if let Some(family) = &frame.font_family {
            view["fontFamily"] = json!(family);
        }
        Some(view)
    }
}

/// What to do about the ranges at the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Linked {
    /// Nothing to link: drop the ranges.
    Clear,
    /// The ranges still hold.
    Keep,
    /// Ask the providers, first dropping the old ranges or not.
    Ask { clear: bool },
}

/// The linked editing requests of one editor.
#[derive(Default)]
pub struct LinkedRequests {
    position: Option<(i64, i64)>,
    version: i64,
}

impl LinkedRequests {
    /// `updateRanges`. `first` is the first linked range, if any.
    pub fn request(
        &mut self,
        version: i64,
        position: (i64, i64),
        active: bool,
        first: Option<Range4>,
    ) -> Linked {
        if !active {
            self.clear();
            return Linked::Clear;
        }
        let holds = first.is_some_and(|r| {
            (r[0], r[1]) <= position && position <= (r[2], r[3])
        });
        if let Some(previous) = self.position {
            if self.version == version && (previous == position || holds) {
                return Linked::Keep;
            }
        }
        let clear = self.position != Some(position) && !holds;
        if clear {
            self.clear();
        }
        self.position = Some(position);
        self.version = version;
        Linked::Ask { clear }
    }

    pub fn clear(&mut self) {
        self.position = None;
    }

    /// An edit was mirrored, making this version.
    pub fn mirrored(&mut self, version: i64) {
        self.version = version;
    }
}

/// Whether an edit is inside the first range, to be mirrored, rather
/// than a reason to ask again.
pub fn mirrors_change(first: Range4, changes: &[Range4]) -> bool {
    !changes.is_empty()
        && changes
            .iter()
            .all(|c| (first[0], first[1]) <= (c[2], c[3]) && (c[0], c[1]) <= (first[2], first[3]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> Candidate {
        Candidate { name: name.to_string(), ai: false }
    }

    #[test]
    fn candidates_are_filtered_focused_and_accepted() {
        let mut rename = Rename::new();
        let session = rename.open([1, 5, 1, 8], "foo", [1, 6, 1, 7], 14.0, true);
        assert!(rename.is_open(session));
        assert_eq!(rename.selection, (1, 2));
        assert_eq!(rename.accept(), None);
        assert!(rename.press());
        assert_eq!(rename.add(vec![named("foo"), named("bar"), named("bar")], 19.0, 7.0), 1);
        rename.focus(true);
        assert_eq!(rename.value, "bar");
        assert_eq!(rename.accept().as_deref(), Some("bar"));
        rename.focus(true);
        assert_eq!((rename.focused, rename.value.as_str()), (-1, "foo"));
        assert_eq!(rename.key("Enter", false, false, false, true, false), None);
        rename.close();
        assert!(!rename.is_open(session));
    }

    #[test]
    fn linked_ranges_are_asked_for_once_per_place() {
        let mut linked = LinkedRequests::default();
        assert_eq!(linked.request(1, (1, 2), true, None), Linked::Ask { clear: true });
        assert_eq!(linked.request(1, (1, 2), true, None), Linked::Keep);
        let first = Some([1, 1, 1, 9]);
        assert_eq!(linked.request(1, (1, 5), true, first), Linked::Keep);
        assert_eq!(linked.request(2, (1, 5), true, first), Linked::Ask { clear: false });
        assert_eq!(linked.request(2, (1, 5), false, first), Linked::Clear);
        assert!(mirrors_change([1, 1, 1, 4], &[[1, 4, 1, 4]]));
        assert!(!mirrors_change([1, 1, 1, 4], &[[1, 5, 1, 5]]));
        assert!(!mirrors_change([1, 1, 1, 4], &[]));
    }
}
