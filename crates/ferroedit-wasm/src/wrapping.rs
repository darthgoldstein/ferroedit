//! The view's soft wrapping for JavaScript.

use ferroedit_core::line_breaks as lb;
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

/// Monaco's line breaks computer for one set of wrapping settings. A
/// line's breaks cross to JavaScript as `[indent, end, column, ...]`.
#[wasm_bindgen]
pub struct LineBreaker(lb::Options);

fn flat(breaks: Option<lb::Breaks>) -> Option<Vec<f64>> {
    breaks.map(|b| {
        let mut out = vec![b.indent];
        for (&offset, &column) in b.offsets.iter().zip(&b.visible) {
            out.extend([offset as f64, column]);
        }
        out
    })
}

#[wasm_bindgen]
impl LineBreaker {
    #[wasm_bindgen(constructor)]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        column: f64,
        tab_size: f64,
        halfwidth: f64,
        fullwidth: f64,
        font_size: f64,
        indent: &str,
        word_break: &str,
        wrap_escaped_line_feeds: bool,
        break_before: &str,
        break_after: &str,
    ) -> LineBreaker {
        let mut options = lb::Options::default();
        options.column = column as i64;
        options.tab_size = tab_size;
        options.halfwidth = halfwidth;
        options.fullwidth = fullwidth;
        options.font_size = font_size;
        options.indent = lb::Indent::parse(indent);
        options.keep_all = word_break == "keepAll";
        options.wrap_escaped_line_feeds = wrap_escaped_line_feeds;
        options.set_break_characters(break_before, break_after);
        LineBreaker(options)
    }

    pub fn compute(&self, text: &JsString) -> Option<Vec<f64>> {
        flat(lb::compute(&self.0, &js_units(text), &[], false))
    }

    /// Breaks a line again from its earlier `[indent, end, column, ...]`.
    pub fn recompute(&self, text: &JsString, previous: &[f64]) -> Option<Vec<f64>> {
        let pairs = previous[1..].chunks_exact(2);
        let previous = lb::Breaks {
            offsets: pairs.clone().map(|p| p[0] as usize).collect(),
            visible: pairs.map(|p| p[1]).collect(),
            indent: previous[0],
        };
        flat(lb::recompute(&self.0, &previous, &js_units(text)))
    }
}
