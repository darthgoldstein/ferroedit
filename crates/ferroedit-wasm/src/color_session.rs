//! The color picker's model for JavaScript.

use ferroedit_core::color_session as cs;
use serde_json::json;
use wasm_bindgen::prelude::*;

use crate::json_to_js;

#[wasm_bindgen(js_name = ColorSession)]
pub struct ColorSession(cs::ColorSession);

#[wasm_bindgen(js_class = ColorSession)]
impl ColorSession {
    #[wasm_bindgen(constructor)]
    pub fn new(red: f64, green: f64, blue: f64, alpha: f64) -> ColorSession {
        ColorSession(cs::ColorSession::new(red, green, blue, alpha))
    }

    /// The color as a provider takes it.
    #[wasm_bindgen(js_name = providerColor)]
    pub fn provider_color(&self) -> JsValue {
        let [red, green, blue, alpha] = self.0.provider_color();
        json_to_js(&json!({ "red": red, "green": green, "blue": blue, "alpha": alpha }))
    }

    #[wasm_bindgen(js_name = setPresentations)]
    pub fn set_presentations(&mut self, labels: Vec<String>) {
        self.0.set_presentations(labels);
    }

    pub fn guess(&mut self, original_text: &str) {
        self.0.guess(original_text);
    }

    #[wasm_bindgen(js_name = nextPresentation)]
    pub fn next_presentation(&mut self) {
        self.0.next_presentation();
    }

    #[wasm_bindgen(getter)]
    pub fn index(&self) -> usize {
        self.0.index()
    }

    /// Whether the picker's change altered the color.
    pub fn pick(&mut self, action: &str, x: f64, y: f64) -> bool {
        self.0.pick(action, x, y)
    }

    pub fn flush(&mut self) {
        self.0.flush();
    }

    #[wasm_bindgen(js_name = revertToFlushed)]
    pub fn revert_to_flushed(&mut self) {
        self.0.revert_to_flushed();
    }

    /// What the picker shows, given the hover's background color.
    pub fn view(&self, background: Option<String>) -> JsValue {
        let picked = self.0.picked();
        let state = picked.to_json();
        json_to_js(&json!({
            "label": self.0.label(),
            "pickedCss": state["css"],
            "originalCss": self.0.original().format_css(),
            "light": self.0.light(background.as_deref()),
            "hsva": state["hsva"],
            "rgba": state["rgba"],
        }))
    }
}

#[wasm_bindgen(js_name = colorHoverWanted)]
pub fn color_hover_wanted(activated_on: &str, source: u8) -> bool {
    cs::hover_wanted(activated_on, source)
}

/// `range` is `[startLine, startColumn, endLine, endColumn]`.
#[wasm_bindgen(js_name = colorAnchorHits)]
pub fn color_anchor_hits(range: Vec<u32>, line: u32, start: u32, end: u32, source: u8) -> bool {
    let Ok(range) = <[u32; 4]>::try_from(range) else {
        return false;
    };
    cs::anchor_hits(
        range.map(i64::from),
        i64::from(line),
        i64::from(start),
        i64::from(end),
        source,
    )
}
