//! Sticky scroll's model choice and line margins for JavaScript.

use ferroedit_core::sticky_session as ss;
use serde::Deserialize;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

use crate::{hn_json, json_to_js, provider_ranges_from, FerroeditEditor};

#[wasm_bindgen(js_name = StickyScroll)]
#[derive(Default)]
pub struct StickyScroll {
    indentation: ss::IndentRegions,
    outline: Option<ss::StickyOutline>,
    /// The folding providers' regions, when one answered.
    folding: Option<Vec<(i64, i64)>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Lines {
    starts: Vec<i64>,
    ends: Vec<i64>,
    /// The line index showing its scope's end instead (Shift held).
    show_end: i64,
    hover_index: i64,
    line_numbers: String,
    cursor_line: i64,
    folding: bool,
    show_folding_controls: String,
}

#[wasm_bindgen(js_class = StickyScroll)]
impl StickyScroll {
    #[wasm_bindgen(constructor)]
    pub fn new() -> StickyScroll {
        StickyScroll::default()
    }

    /// Keeps the providers' outline (`[providerId, symbols]` rows, or
    /// null) until the next one arrives. Returns whether it has symbols.
    #[wasm_bindgen(js_name = setSymbols)]
    pub fn set_symbols(&mut self, symbol_groups: JsValue) -> bool {
        self.outline = ss::StickyOutline::new(hn_json(&symbol_groups));
        self.outline.is_some()
    }

    /// Keeps the folding providers' ranges (`[start, end, kind, rank]`
    /// rows, or null when none answered) until the next ones arrive.
    #[wasm_bindgen(js_name = setFoldingRanges)]
    pub fn set_folding_ranges(
        &mut self,
        editor: &FerroeditEditor,
        ranges: JsValue,
    ) -> Result<(), JsValue> {
        self.folding = provider_ranges_from(ranges)?.map(|ranges| {
            editor
                .ed()
                .provider_folding_regions(ranges)
                .into_iter()
                .map(|(start, end)| (start as i64, end as i64))
                .collect()
        });
        Ok(())
    }

    /// The sticky state from the first model that applies. `base` is
    /// `stickyState`'s input without the model; `indent_key` names
    /// what the indentation regions were computed from.
    pub fn state(
        &mut self,
        editor: &FerroeditEditor,
        base: JsValue,
        default_model: &str,
        indent_key: &str,
    ) -> Result<JsValue, JsValue> {
        let base = hn_json(&base);
        let editor = editor.ed();
        let state = ss::model_state(
            &base,
            default_model,
            self.outline.as_ref(),
            || self.folding.clone(),
            || {
                self.indentation
                    .get(indent_key, || {
                        editor
                            .indent_folding_regions()
                            .into_iter()
                            .map(|(start, end)| (start as i64, end as i64))
                            .collect()
                    })
                    .to_vec()
            },
        );
        Ok(json_to_js(&state))
    }

    /// Each sticky line's number and margin.
    pub fn margins(&self, editor: &FerroeditEditor, input: JsValue) -> Result<JsValue, JsValue> {
        let input: Lines = serde_wasm_bindgen::from_value(input)?;
        let regions = editor.ed().folding_regions();
        let options = ss::MarginOptions {
            line_numbers: &input.line_numbers,
            cursor_line: input.cursor_line,
            folding: input.folding,
            show_folding_controls: &input.show_folding_controls,
        };
        let margins: Vec<Value> = input
            .starts
            .iter()
            .zip(&input.ends)
            .enumerate()
            .map(|(index, (&start, &end))| {
                let index = index as i64;
                let line = if input.show_end == index { end } else { start };
                let region = regions
                    .iter()
                    .find(|region| region.0 as i64 == line)
                    .map(|region| region.2);
                let margin = ss::margin(line, index, region, input.hover_index, options);
                json!({
                    "n": margin.line,
                    "label": margin.label,
                    "folding": margin.folding,
                    "foldingVisible": margin.folding_visible,
                })
            })
            .collect();
        Ok(json_to_js(&Value::Array(margins)))
    }
}

/// The sticky line a focus command moves to (`id` without its
/// `editor.action.`), or `undefined`.
#[wasm_bindgen(js_name = stickyFocusTarget)]
pub fn sticky_focus_target(id: &str, focused: i32, count: usize) -> Option<u32> {
    ss::focus_target(id, focused.into(), count as i64).map(|line| line as u32)
}

#[wasm_bindgen(js_name = stickyFoldScrollTop)]
pub fn sticky_fold_scroll_top(scroll_top: f64, index: u32, line_height: f64, was_collapsed: bool) -> f64 {
    ss::fold_scroll_top(scroll_top, index.into(), line_height, was_collapsed)
}
