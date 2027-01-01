//! The editor's layout info for JavaScript.

use ferroedit_core::layout;
use serde::Deserialize;
use wasm_bindgen::prelude::*;

use crate::{hn_json, json_to_js};

/// Computes `EditorLayoutInfo`, keeping the minimap's last fit layout.
#[wasm_bindgen]
#[derive(Default)]
pub struct LayoutComputer {
    memory: layout::Memory,
}

#[wasm_bindgen]
impl LayoutComputer {
    #[wasm_bindgen(constructor)]
    pub fn new() -> LayoutComputer {
        LayoutComputer::default()
    }

    pub fn compute(&mut self, input: &JsValue) -> Result<JsValue, JsValue> {
        let input = layout::Input::deserialize(hn_json(input))
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        Ok(json_to_js(&layout::compute(&input, &mut self.memory)))
    }
}
