//! The way of a view event through the editor, for JavaScript.

use ferroedit_core::view_events as ve;
use wasm_bindgen::prelude::*;

/// The steps an event takes, in order (`view_events::route`).
#[wasm_bindgen(js_name = viewEventRoute)]
pub fn view_event_route(event: JsValue) -> Result<JsValue, JsValue> {
    let event: ve::Event = serde_wasm_bindgen::from_value(event)?;
    Ok(serde_wasm_bindgen::to_value(&ve::route(&event))?)
}

#[wasm_bindgen(js_name = zoomedFontSize)]
pub fn zoomed_font_size(size: f64, delta_y: f64) -> f64 {
    ve::zoomed_font_size(size, delta_y)
}
