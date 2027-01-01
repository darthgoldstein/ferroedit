//! The quick input's behaviour for JavaScript.

use ferroedit_core::quick_input_session as qi;
use serde_json::json;
use wasm_bindgen::prelude::*;

use crate::json_to_js;

#[wasm_bindgen(js_name = QuickInput)]
pub struct QuickInput(qi::QuickInput);

#[wasm_bindgen(js_class = QuickInput)]
impl QuickInput {
    #[wasm_bindgen(constructor)]
    pub fn new(pick: bool, value: &str, select_from: usize, session: u32) -> QuickInput {
        QuickInput(qi::QuickInput::new(pick, value, select_from, session))
    }

    #[wasm_bindgen(getter)]
    pub fn value(&self) -> String {
        self.0.value().to_string()
    }

    #[wasm_bindgen(getter, js_name = selectionStart)]
    pub fn selection_start(&self) -> usize {
        self.0.selection().0
    }

    #[wasm_bindgen(getter, js_name = selectionEnd)]
    pub fn selection_end(&self) -> usize {
        self.0.selection().1
    }

    #[wasm_bindgen(getter)]
    pub fn session(&self) -> u32 {
        self.0.session()
    }

    #[wasm_bindgen(getter)]
    pub fn active(&self) -> i32 {
        self.0.active() as i32
    }

    #[wasm_bindgen(getter, js_name = scrollTop)]
    pub fn scroll_top(&self) -> i32 {
        self.0.scroll_top() as i32
    }

    #[wasm_bindgen(getter, js_name = hidesActiveDescendant)]
    pub fn hides_active_descendant(&self) -> bool {
        self.0.hides_active_descendant()
    }

    #[wasm_bindgen(js_name = hideActiveDescendant)]
    pub fn hide_active_descendant(&mut self) {
        self.0.hide_active_descendant();
    }

    pub fn typed(&mut self, value: &str) {
        self.0.typed(value);
    }

    #[wasm_bindgen(js_name = showAgain)]
    pub fn show_again(&mut self, value: &str, prefix: &str, preserve: bool, session: u32) -> bool {
        self.0.show_again(value, prefix, preserve, session)
    }

    /// Each row's height, and whether a separator is attached to it.
    #[wasm_bindgen(js_name = setRows)]
    pub fn set_rows(&mut self, heights: Vec<u32>, separators: Vec<u8>) {
        self.0.set_rows(
            heights
                .into_iter()
                .zip(separators)
                .map(|(height, separator)| qi::Row {
                    height: i64::from(height),
                    separator: separator != 0,
                })
                .collect(),
        );
    }

    #[wasm_bindgen(js_name = removeRow)]
    pub fn remove_row(&mut self, index: usize) {
        self.0.remove_row(index);
    }

    #[wasm_bindgen(js_name = listHeight)]
    pub fn list_height(&self, editor_height: f64) -> i32 {
        self.0.list_height(editor_height) as i32
    }

    #[wasm_bindgen(js_name = setActive)]
    pub fn set_active(&mut self, index: i32, editor_height: f64) {
        self.0.set_active(i64::from(index), editor_height);
    }

    pub fn activate(&mut self, how: &str, at: i32, editor_height: f64) {
        self.0.activate(how, i64::from(at), editor_height);
    }

    /// Bit 1: another row is active; bit 2: focus the input again.
    pub fn focus(&mut self, what: &str, editor_height: f64) -> u8 {
        let moved = self.0.focus(what, editor_height);
        u8::from(moved.moved) | u8::from(moved.refocus) << 1
    }

    /// What a key asks for: '' (the input's), `handled`, `accept`,
    /// `background`, `hide`, or a focus move.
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
    ) -> String {
        match self.0.key(key, ctrl, alt, meta, is_mac, background, session) {
            qi::Key::Pass => "",
            qi::Key::Handled => "handled",
            qi::Key::Accept => "accept",
            qi::Key::AcceptInBackground => "background",
            qi::Key::Hide => "hide",
            qi::Key::Focus(what) => what,
        }
        .to_string()
    }
}

/// The commands last used from the palette.
#[wasm_bindgen(js_name = CommandHistory)]
#[derive(Default)]
pub struct CommandHistory(qi::CommandHistory);

#[wasm_bindgen(js_class = CommandHistory)]
impl CommandHistory {
    #[wasm_bindgen(constructor)]
    pub fn new() -> CommandHistory {
        CommandHistory::default()
    }

    pub fn record(&mut self, id: &str) {
        self.0.record(id);
    }

    pub fn remove(&mut self, id: &str) {
        self.0.remove(id);
    }

    /// `[id, when]` pairs.
    pub fn entries(&self) -> JsValue {
        json_to_js(&json!(self.0.entries()))
    }
}
