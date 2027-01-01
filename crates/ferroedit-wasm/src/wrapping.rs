//! The view's soft wrapping for JavaScript.

use ferroedit_core::line_breaks as lb;
use ferroedit_core::TextModel;
use ferroedit_core::view_model::Projection;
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

#[wasm_bindgen(js_class = FerroeditEditor)]
impl FerroeditEditor {
    /// The wrapping settings the view lines follow; a column of -1 turns
    /// wrapping off.
    #[wasm_bindgen(js_name = setWrapping)]
    #[allow(clippy::too_many_arguments)]
    pub fn set_wrapping(
        &self,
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
    ) {
        let breaker = LineBreaker::new(
            column, tab_size, halfwidth, fullwidth, font_size, indent, word_break,
            wrap_escaped_line_feeds, break_before, break_after,
        );
        self.view_lines.borrow_mut().1 = breaker.0;
    }

    /// The view lines as the model, the folding and the settings are now.
    fn projected<R>(&self, with: impl FnOnce(&Projection, &TextModel) -> R) -> R {
        let editor = self.ed();
        let hidden = editor.view_hidden_ranges();
        let mut view = self.view_lines.borrow_mut();
        let (projection, options) = &mut *view;
        projection.update(editor.model(), options, &hidden);
        with(projection, editor.model())
    }

    #[wasm_bindgen(js_name = viewLineCount)]
    pub fn view_line_count(&self) -> usize {
        self.projected(|view, _| view.view_line_count())
    }

    /// How many view lines come before a model line.
    #[wasm_bindgen(js_name = viewLinesBefore)]
    pub fn view_lines_before(&self, line: usize) -> usize {
        self.projected(|view, _| view.view_lines_before(line))
    }

    /// `[viewLine, viewColumn]` of a model position.
    #[wasm_bindgen(js_name = viewPosition)]
    pub fn view_position(&self, line: usize, column: usize) -> Vec<u32> {
        self.projected(|view, _| {
            let (line, column) = view.view_position(line, column);
            vec![line as u32, column.min(u32::MAX as usize) as u32]
        })
    }

    /// `[line, column]` of a view position.
    #[wasm_bindgen(js_name = modelPosition)]
    pub fn model_position(&self, view_line: usize, column: usize) -> Vec<u32> {
        self.projected(|view, _| {
            let (line, column) = view.model_position(view_line, column);
            vec![line as u32, column as u32]
        })
    }

    /// `[line, index, start, end, indent]` of a view line.
    #[wasm_bindgen(js_name = viewSegment)]
    pub fn view_segment(&self, view_line: usize) -> Vec<u32> {
        self.projected(|view, model| {
            let s = view.segment(view_line, |line| {
                model.line_content_units(line).map_or(0, |text| text.len())
            });
            [s.line, s.index, s.start, s.end, s.indent].iter().map(|&n| n as u32).collect()
        })
    }
}
