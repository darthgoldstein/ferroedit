//! The mouse's decisions for JavaScript.

use ferroedit_core::mouse_session as ms;
use serde::Deserialize;
use serde_json::json;
use wasm_bindgen::prelude::*;

use crate::{json_to_js, FerroeditEditor};

/// `getTargetAtClientPoint`'s answer (`mouse_session::target`).
#[wasm_bindgen(js_name = mouseTarget)]
pub fn mouse_target(input: JsValue) -> Result<JsValue, JsValue> {
    let input: serde_json::Value = serde_wasm_input(&input)?;
    js_sys::JSON::parse(&ferroedit_core::mouse_session::target(&input).to_string())
}

/// The column the pointer means among a hit column and its neighbours.
#[wasm_bindgen(js_name = mouseNearestColumn)]
pub fn mouse_nearest_column(x: f64, column: i32, previous: Option<f64>, left: f64, next: Option<f64>) -> i32 {
    ferroedit_core::mouse_session::nearest_column(x, i64::from(column), previous, left, next) as i32
}

/// `[line, column]` of the position a view zone gives the pointer.
#[wasm_bindgen(js_name = mouseZonePosition)]
pub fn mouse_zone_position(after: i32, line_count: i32, before_column: i32, upper_half: bool) -> Vec<i32> {
    let (_, _, position) = ferroedit_core::mouse_session::zone_positions(
        i64::from(after),
        i64::from(line_count),
        i64::from(before_column),
        upper_half,
    );
    vec![position.0 as i32, position.1 as i32]
}

fn serde_wasm_input(input: &JsValue) -> Result<serde_json::Value, JsValue> {
    let text = String::from(js_sys::JSON::stringify(input)?);
    serde_json::from_str(&text).map_err(|error| JsValue::from_str(&error.to_string()))
}

/// What a left press starts: `{ kind, count?, extend? }`, `kind` one
/// of `nothing`, `lines`, `dragText`, `clicks`, `addCursor`, `select`,
/// `columnSelect`.
#[wasm_bindgen(js_name = mousePress)]
pub fn mouse_press(down: JsValue) -> Result<JsValue, JsValue> {
    #[derive(Deserialize, Default)]
    #[serde(default, rename_all = "camelCase")]
    struct Down {
        target: String,
        glyph_margin: bool,
        select_on_line_numbers: bool,
        detail: u32,
        shift: bool,
        multi: bool,
        alt: bool,
        other_modifier: bool,
        column_selection: bool,
        can_drag_text: bool,
    }
    let down: Down = serde_wasm_bindgen::from_value(down)?;
    let press = ms::press(ms::Down {
        target: &down.target,
        glyph_margin: down.glyph_margin,
        select_on_line_numbers: down.select_on_line_numbers,
        detail: down.detail,
        shift: down.shift,
        multi: down.multi,
        column: ms::selects_columns(
            down.shift,
            down.alt,
            down.shift,
            down.multi,
            down.other_modifier,
            down.column_selection,
        ),
        other_modifier: down.other_modifier,
        can_drag_text: down.can_drag_text,
    });
    Ok(json_to_js(&match press {
        ms::Press::Nothing => json!({ "kind": "nothing" }),
        ms::Press::Lines => json!({ "kind": "lines" }),
        ms::Press::DragText => json!({ "kind": "dragText" }),
        ms::Press::Clicks(count) => json!({ "kind": "clicks", "count": count }),
        ms::Press::AddCursor => json!({ "kind": "addCursor" }),
        ms::Press::Select { extend } => json!({ "kind": "select", "extend": extend }),
        ms::Press::ColumnSelect => json!({ "kind": "columnSelect" }),
    }))
}

fn pair(values: &[u32]) -> (i64, i64) {
    match values {
        [a, b, ..] => ((*a).into(), (*b).into()),
        _ => (1, 1),
    }
}

/// Whether a drag's move selects columns.
#[wasm_bindgen(js_name = mouseDragsColumns)]
pub fn mouse_drags_columns(alt: bool, shift: bool, multi: bool, other_modifier: bool, column_selection: bool) -> bool {
    ms::selects_columns(true, alt, shift, multi, other_modifier, column_selection)
}

/// The selection a drag to `to` makes, as anchor then position.
/// `anchor_line` is 0 for none, `word_anchor` is `[line, start, end]`
/// or empty, and `word` is `[start, end]` at `to` or empty.
#[allow(clippy::too_many_arguments)]
#[wasm_bindgen(js_name = mouseDragSelection)]
pub fn mouse_drag_selection(
    editor: &FerroeditEditor,
    count: u32,
    anchor_line: u32,
    anchor: Vec<u32>,
    word_anchor: Vec<u32>,
    multi: bool,
    to: Vec<u32>,
    word: Vec<u32>,
) -> Vec<u32> {
    let editor = editor.ed();
    let lines = editor.model().line_count();
    let drag = ms::Drag {
        count,
        anchor_line: (anchor_line != 0).then_some(anchor_line.into()),
        anchor: pair(&anchor),
        word: match word_anchor[..] {
            [line, start, end] => Some((line.into(), start.into(), end.into())),
            _ => None,
        },
        multi,
    };
    let word = (word.len() == 2).then(|| pair(&word));
    ms::drag_selection(drag, pair(&to), word, lines as i64, |line| {
        usize::try_from(line)
            .ok()
            .and_then(|line| editor.model().line_max_column(line))
            .unwrap_or(1) as i64
    })
    .iter()
    .map(|&v| v.max(0) as u32)
    .collect()
}

#[wasm_bindgen(js_name = mouseDragScroll)]
pub fn mouse_drag_scroll(outside: f64, unit: f64, viewport: f64, elapsed: f64, rate: f64) -> f64 {
    ms::drag_scroll_pixels(outside, unit, viewport, elapsed, rate)
}

/// `{ side, distance }` for a point past the content's edges, or
/// `undefined`.
#[wasm_bindgen(js_name = mouseOutside)]
pub fn mouse_outside(x: f64, y: f64, height: f64, content_left: f64, content_right: f64) -> JsValue {
    match ms::outside(x, y, height, content_left, content_right) {
        Some((side, distance)) => json_to_js(&json!({ "side": side, "distance": distance })),
        None => JsValue::UNDEFINED,
    }
}

/// Where a dragged selection (`[startLine, startColumn, endLine,
/// endColumn]`) lands, or `undefined` for no change.
#[wasm_bindgen(js_name = mouseDropped)]
pub fn mouse_dropped(from: Vec<u32>, line: u32, column: u32, copy: bool) -> Option<Vec<u32>> {
    let [a, b, c, d] = from[..] else {
        return None;
    };
    ms::dropped([a.into(), b.into(), c.into(), d.into()], (line.into(), column.into()), copy)
        .map(|selection| selection.iter().map(|&v| v.max(0) as u32).collect())
}
