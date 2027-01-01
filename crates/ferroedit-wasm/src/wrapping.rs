//! The view's soft wrapping for JavaScript.

use ferroedit_core::wrapping as wr;
use js_sys::JsString;
use wasm_bindgen::prelude::*;

use crate::{js_units, FerroeditEditor};

/// The most characters a view line holds, or 0 without wrapping.
#[wasm_bindgen(js_name = wrapBudget)]
pub fn wrap_budget(mode: &str, column: f64, font_size: f64, viewport_width: f64) -> usize {
    wr::budget(wr::Wrapping { mode, column, font_size, viewport_width })
}

/// Where each view line after the first starts.
#[wasm_bindgen(js_name = wrapBreaks)]
pub fn wrap_breaks(text: &JsString, budget: usize) -> Vec<u32> {
    wr::breaks(&js_units(text), budget).iter().map(|&at| at as u32).collect()
}

/// The view lines wrapping adds over the model lines outside `hidden`
/// (ascending `[start, end]` pairs).
#[wasm_bindgen(js_name = wrappedExtraLines)]
pub fn wrapped_extra_lines(editor: &FerroeditEditor, budget: usize, hidden: Vec<u32>) -> usize {
    let editor = editor.ed();
    let model = editor.model();
    let mut hidden = hidden.chunks_exact(2).map(|r| (r[0] as usize, r[1] as usize)).peekable();
    let mut extra = 0;
    for line in 1..=model.line_count() {
        while hidden.peek().is_some_and(|&(_, end)| end < line) {
            hidden.next();
        }
        if hidden.peek().is_some_and(|&(start, _)| start <= line) {
            continue;
        }
        if let Some(text) = model.line_content_units(line) {
            extra += wr::breaks(&text, budget).len();
        }
    }
    extra
}
