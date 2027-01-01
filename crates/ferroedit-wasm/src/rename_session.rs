//! The wasm face of `ferroedit_core::rename_session`: one editor's
//! rename input and linked editing requests. The shell keeps the
//! providers, their tokens and the decorations.

use ferroedit_core::rename::Range4;
use ferroedit_core::rename_session::{self as core, Candidate, Linked, RenameFrame, RenameKey};
use serde_json::Value;
use wasm_bindgen::prelude::*;

use crate::js_to_json;

fn parsed(value: &JsValue) -> Value {
    js_to_json(value).unwrap_or(Value::Null)
}

fn range(value: &Value) -> Range4 {
    let part = |key: &str| value.get(key).and_then(Value::as_i64).unwrap_or(0);
    [part("startLineNumber"), part("startColumn"), part("endLineNumber"), part("endColumn")]
}

#[wasm_bindgen]
pub struct RenameSession {
    rename: core::Rename,
}

#[wasm_bindgen]
impl RenameSession {
    #[wasm_bindgen(constructor)]
    pub fn new() -> RenameSession {
        RenameSession { rename: core::Rename::new() }
    }

    /// Opens the input and returns the session's number.
    pub fn open(
        &mut self,
        at: JsValue,
        current_name: &str,
        selection: JsValue,
        font_size: f64,
        asks: bool,
    ) -> u32 {
        let (at, selection) = (range(&parsed(&at)), range(&parsed(&selection)));
        self.rename.open(at, current_name, selection, font_size, asks)
    }

    #[wasm_bindgen(js_name = isOpen)]
    pub fn is_open(&self, session: u32) -> bool {
        self.rename.is_open(session)
    }

    pub fn close(&mut self) {
        self.rename.close();
    }

    #[wasm_bindgen(getter)]
    pub fn visible(&self) -> bool {
        self.rename.visible
    }

    #[wasm_bindgen(getter)]
    pub fn value(&self) -> String {
        self.rename.value.clone()
    }

    #[wasm_bindgen(getter, js_name = selectionStart)]
    pub fn selection_start(&self) -> u32 {
        self.rename.selection.0.max(0) as u32
    }

    #[wasm_bindgen(getter, js_name = selectionEnd)]
    pub fn selection_end(&self) -> u32 {
        self.rename.selection.1.max(0) as u32
    }

    /// `[line, column]` where the renamed range starts.
    #[wasm_bindgen(js_name = rangeStart)]
    pub fn range_start(&self) -> Option<Vec<u32>> {
        self.rename.range_start().map(|(line, column)| vec![line as u32, column as u32])
    }

    /// Typing (with the input's value) or clicking in the input.
    pub fn edit(&mut self, value: Option<String>) {
        self.rename.edit(value.as_deref());
    }

    /// `accept`, `cancel`, `next`, `previous`, `caret` or nothing.
    pub fn key(
        &self,
        key: &str,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
        mac: bool,
    ) -> Option<String> {
        self.rename.key(key, ctrl, meta, alt, shift, mac).map(|key| {
            match key {
                RenameKey::Accept => "accept",
                RenameKey::Cancel => "cancel",
                RenameKey::Next => "next",
                RenameKey::Previous => "previous",
                RenameKey::Caret => "caret",
            }
            .to_string()
        })
    }

    pub fn focus(&mut self, next: bool) -> bool {
        self.rename.focus(next)
    }

    pub fn point(&mut self, index: u32, fill: bool) {
        self.rename.point(index as usize, fill);
    }

    /// The new name, or nothing when accepting cancels.
    pub fn accept(&self) -> Option<String> {
        self.rename.accept()
    }

    pub fn press(&mut self) -> bool {
        self.rename.press()
    }

    pub fn unasked(&mut self) {
        self.rename.unasked();
    }

    /// Adds `{name, ai}` suggestions and returns how many were new.
    pub fn add(&mut self, names: JsValue, line_height: f64, char_width: f64) -> u32 {
        let names = parsed(&names)
            .as_array()
            .map(|names| {
                names
                    .iter()
                    .map(|name| Candidate {
                        name: name
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        ai: name.get("ai").and_then(Value::as_bool).unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.rename.add(names, line_height, char_width) as u32
    }

    pub fn room(&self, below: bool, label_height: f64, input_height: f64) -> f64 {
        self.rename.room(below, label_height, input_height)
    }

    #[wasm_bindgen(js_name = setRoom)]
    pub fn set_room(&mut self, available_height: f64, minimum_width: f64) {
        self.rename.set_room(available_height, minimum_width);
    }

    /// The widget's input as JSON, or nothing to draw.
    pub fn view(&mut self, frame: JsValue) -> Option<String> {
        let frame = parsed(&frame);
        let number = |key: &str| frame.get(key).and_then(Value::as_f64);
        let or_zero = |key: &str| number(key).unwrap_or(0.0);
        let frame = RenameFrame {
            anchor: (or_zero("anchorLeft"), or_zero("anchorTop")),
            line_top: number("lineTop"),
            line_height: or_zero("lineHeight"),
            root: (or_zero("rootLeft"), or_zero("rootTop"), or_zero("rootWidth")),
            window: (or_zero("windowWidth"), or_zero("windowHeight")),
            font_family: frame.get("fontFamily").and_then(Value::as_str).map(str::to_string),
            font_size: or_zero("fontSize"),
            letter_spacing: or_zero("letterSpacing"),
            mac: frame.get("mac").and_then(Value::as_bool).unwrap_or(false),
        };
        self.rename.view(&frame).map(|view| view.to_string())
    }
}

impl Default for RenameSession {
    fn default() -> Self {
        RenameSession::new()
    }
}

#[wasm_bindgen]
#[derive(Default)]
pub struct LinkedSession {
    requests: core::LinkedRequests,
}

#[wasm_bindgen]
impl LinkedSession {
    #[wasm_bindgen(constructor)]
    pub fn new() -> LinkedSession {
        LinkedSession::default()
    }

    /// What to do at the cursor: `clear`, `keep`, `ask` or `clearAsk`.
    /// `first` is the first linked range, if any.
    pub fn request(
        &mut self,
        version: f64,
        line: u32,
        column: u32,
        active: bool,
        first: JsValue,
    ) -> String {
        let first = first.is_object().then(|| range(&parsed(&first)));
        let position = (i64::from(line), i64::from(column));
        match self.requests.request(version as i64, position, active, first) {
            Linked::Clear => "clear",
            Linked::Keep => "keep",
            Linked::Ask { clear: false } => "ask",
            Linked::Ask { clear: true } => "clearAsk",
        }
        .to_string()
    }

    pub fn clear(&mut self) {
        self.requests.clear();
    }

    pub fn mirrored(&mut self, version: f64) {
        self.requests.mirrored(version as i64);
    }
}

/// Whether the changed ranges all touch the first linked range.
#[wasm_bindgen(js_name = linkedMirrorsChange)]
pub fn mirrors_change(first: JsValue, changes: JsValue) -> bool {
    let changes: Vec<Range4> = parsed(&changes)
        .as_array()
        .map(|changes| changes.iter().map(range).collect())
        .unwrap_or_default();
    core::mirrors_change(range(&parsed(&first)), &changes)
}
