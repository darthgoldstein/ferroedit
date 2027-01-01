//! The wasm face of `ferroedit_core::hover_session`: one editor's content
//! hover. The shell keeps the part objects, calls the providers, runs the
//! timers and draws through the view.

use ferroedit_core::hover;
use ferroedit_core::hover_session::{self as core, Anchor, Move, Shown, Span};
use js_sys::{Array, Reflect};
use serde_json::json;
use wasm_bindgen::prelude::*;

use crate::json_to_js;

fn property(value: &JsValue, key: &str) -> JsValue {
    if value.is_object() {
        Reflect::get(value, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
    } else {
        JsValue::UNDEFINED
    }
}

fn span(value: &JsValue) -> Span {
    let number = |key: &str| property(value, key).as_f64().unwrap_or(0.0) as i64;
    (number("startLineNumber"), number("startColumn"), number("endLineNumber"), number("endColumn"))
}

/// `{range, inlay, inlayIndex, mouseX, mouseY}`.
fn anchor(value: &JsValue) -> Option<Anchor> {
    if !value.is_object() {
        return None;
    }
    let number = |key: &str| property(value, key).as_f64();
    Some(Anchor {
        range: span(&property(value, "range")),
        inlay: number("inlay").map(|item| (item as i64, number("inlayIndex").unwrap_or(-1.0) as i64)),
        mouse: number("mouseX").zip(number("mouseY")),
    })
}

#[wasm_bindgen]
pub struct HoverSession {
    session: core::Session,
}

#[wasm_bindgen]
impl HoverSession {
    #[wasm_bindgen(constructor)]
    pub fn new() -> HoverSession {
        HoverSession { session: core::Session::new() }
    }

    #[wasm_bindgen(setter, js_name = mouseDown)]
    pub fn set_mouse_down(&mut self, down: bool) {
        self.session.mouse_down = down;
    }

    #[wasm_bindgen(getter)]
    pub fn focused(&self) -> bool {
        self.session.focused
    }

    #[wasm_bindgen(setter)]
    pub fn set_focused(&mut self, focused: bool) {
        self.session.focused = focused;
    }

    /// The focused part of the widget, or -1.
    #[wasm_bindgen(getter, js_name = focusedPart)]
    pub fn focused_part(&self) -> i32 {
        self.session.focused_part as i32
    }

    #[wasm_bindgen(setter, js_name = focusedPart)]
    pub fn set_focused_part(&mut self, part: i32) {
        self.session.focused_part = i64::from(part);
    }

    /// Where the view put the widget; a widget without width is not there.
    pub fn place(&mut self, left: f64, top: f64, width: f64, height: f64) {
        self.session.placement = (width > 0.0).then_some((left, top, width, height));
    }

    #[wasm_bindgen(js_name = setResized)]
    pub fn set_resized(&mut self, width: f64, height: f64) {
        self.session.resized = (width, height);
    }

    #[wasm_bindgen(getter, js_name = resizedWidth)]
    pub fn resized_width(&self) -> f64 {
        self.session.resized.0
    }

    #[wasm_bindgen(getter, js_name = resizedHeight)]
    pub fn resized_height(&self) -> f64 {
        self.session.resized.1
    }

    #[wasm_bindgen(js_name = onWidget)]
    pub fn on_widget(&self, x: f64, y: f64, origin_left: f64, origin_top: f64) -> bool {
        self.session.on_widget(x, y, (origin_left, origin_top))
    }

    /// `leave`, `leaveToWidget`, `drag`, `keep`, `delay` or `react`.
    #[wasm_bindgen(js_name = mouseMove)]
    #[allow(clippy::too_many_arguments)]
    pub fn mouse_move(
        &self,
        x: f64,
        y: f64,
        left: f64,
        top: f64,
        width: f64,
        height: f64,
        in_widget: bool,
        sticky: bool,
        hiding_delay: f64,
    ) -> String {
        let editor = (left, top, width, height);
        match self.session.mouse_move(x, y, editor, in_widget, sticky, hiding_delay as i64) {
            Move::Leave => "leave",
            Move::LeaveToWidget => "leaveToWidget",
            Move::Drag => "drag",
            Move::Keep => "keep",
            Move::Delay => "delay",
            Move::React => "react",
        }
        .to_string()
    }

    /// What showing at an anchor means: `{shows, clear, keep, start}`.
    pub fn show(
        &mut self,
        at: JsValue,
        mouse_x: Option<f64>,
        mouse_y: Option<f64>,
        origin_left: f64,
        origin_top: f64,
        sticky: bool,
    ) -> JsValue {
        let at = anchor(&at);
        let showing =
            self.session.show(at.as_ref(), mouse_x.zip(mouse_y), (origin_left, origin_top), sticky);
        json_to_js(&json!({
            "shows": showing.shows,
            "clear": showing.clear,
            "keep": showing.keep,
            "start": showing.start,
        }))
    }

    /// `{seq, firstWait, loadingAfter}`, or null when the running
    /// computation is for the same thing.
    pub fn start(&mut self, at: JsValue, mode: i32, source: i32, delay: f64) -> JsValue {
        let Some(at) = anchor(&at) else { return JsValue::NULL };
        match self.session.start(&at, mode, source, delay as i64) {
            Some(start) => json_to_js(&json!({
                "seq": start.seq,
                "firstWait": start.first_wait,
                "loadingAfter": start.loading_after,
            })),
            None => JsValue::NULL,
        }
    }

    pub fn cancel(&mut self) {
        self.session.cancel();
    }

    #[wasm_bindgen(js_name = isCurrent)]
    pub fn is_current(&self, seq: u32) -> bool {
        self.session.is_current(seq)
    }

    #[wasm_bindgen(js_name = triggerAsync)]
    pub fn trigger_async(&mut self, seq: u32, delay: f64) -> Option<u32> {
        self.session.trigger_async(seq, delay as i64).map(|wait| wait as u32)
    }

    pub fn expect(&mut self, seq: u32, participants: u32) {
        self.session.expect(seq, participants);
    }

    #[wasm_bindgen(js_name = participantDone)]
    pub fn participant_done(&mut self, seq: u32) -> bool {
        self.session.participant_done(seq)
    }

    #[wasm_bindgen(js_name = allDone)]
    pub fn all_done(&mut self, seq: u32) {
        self.session.all_done(seq);
    }

    #[wasm_bindgen(js_name = triggerSync)]
    pub fn trigger_sync(&mut self, seq: u32) -> bool {
        self.session.trigger_sync(seq)
    }

    pub fn loading(&mut self, seq: u32) -> bool {
        self.session.loading(seq)
    }

    /// `{loading, complete}` when a result is to be sent.
    pub fn fire(&self, seq: u32) -> JsValue {
        match self.session.fire(seq) {
            Some(fired) => json_to_js(&json!({ "loading": fired.loading, "complete": fired.complete })),
            None => JsValue::NULL,
        }
    }

    pub fn replaces(&mut self, complete: bool, parts: Vec<u32>, insist: bool) -> bool {
        self.session.replaces(complete, &parts, insist)
    }

    /// A result is shown: `parts` are numbers and `ranges` their ranges.
    #[wasm_bindgen(js_name = setShown)]
    #[allow(clippy::too_many_arguments)]
    pub fn set_shown(
        &mut self,
        at: JsValue,
        source: i32,
        insist: bool,
        complete: bool,
        show_line: f64,
        parts: Vec<u32>,
        ranges: Array,
    ) {
        let parts = parts.into_iter().zip(ranges.iter().map(|r| span(&r))).collect();
        self.session.set_shown(anchor(&at).map(|at| Shown {
            anchor: at,
            source,
            insist,
            complete,
            show_line: show_line as i64,
            parts,
        }));
    }

    /// The shown result's parts changed in place.
    #[wasm_bindgen(js_name = setParts)]
    pub fn set_parts(&mut self, parts: Vec<u32>, ranges: Array) {
        self.session.set_parts(parts.into_iter().zip(ranges.iter().map(|r| span(&r))).collect());
    }

    #[wasm_bindgen(js_name = clearShown)]
    pub fn clear_shown(&mut self) {
        self.session.set_shown(None);
    }

    /// `[action, used]` for a key on the focused widget.
    #[wasm_bindgen(js_name = widgetKey)]
    pub fn widget_key(&mut self, key: &str, code: &str, modifier: bool, alt: bool, shift: bool) -> Array {
        let (action, used) = self.session.widget_key(key, code, modifier, alt, shift);
        Array::of2(&JsValue::from_str(action), &JsValue::from_bool(used))
    }

    /// Whether quick fixes are to be looked for at a marker.
    #[wasm_bindgen(js_name = lookupNeeded)]
    pub fn lookup_needed(&self, marker: &str) -> bool {
        self.session.lookup_needed(marker)
    }

    #[wasm_bindgen(js_name = lookedUp)]
    pub fn looked_up(&mut self, marker: &str, has_fixes: bool) {
        self.session.looked_up(marker, has_fixes);
    }
}

impl Default for HoverSession {
    fn default() -> Self {
        HoverSession::new()
    }
}

/// Whether the mouse is over text, given the nearest column's caret.
#[wasm_bindgen(js_name = hoverHitIsText)]
#[allow(clippy::too_many_arguments)]
pub fn hit_is_text(
    empty: bool,
    dx: f64,
    dy: f64,
    line_height: f64,
    char_width: f64,
    at_line_end: bool,
    line_exists: bool,
) -> bool {
    hover::hit_is_text(empty, dx, dy, line_height, char_width, at_line_end, line_exists)
}

/// The warnings the markdown participant adds on a long line.
#[wasm_bindgen(js_name = hoverLongLineWarnings)]
pub fn long_line_warnings(
    line_length: f64,
    anchor_column: f64,
    stop_rendering_after: f64,
    max_tokenization_length: Option<f64>,
    show: bool,
) -> Array {
    hover::long_line_warnings(
        line_length as i64,
        anchor_column as i64,
        stop_rendering_after as i64,
        max_tokenization_length.map(|m| m as i64),
        show,
    )
    .into_iter()
    .map(JsValue::from_str)
    .collect()
}

/// `{reason, kind}`: why the unicode highlighter marked a character.
#[wasm_bindgen(js_name = hoverUnicodeReason)]
pub fn unicode_reason(code_point: u32, kind: &str, confusable_with: &str) -> JsValue {
    let (reason, number) = hover::unicode_reason(code_point, kind, confusable_with);
    json_to_js(&json!({ "reason": reason, "kind": number }))
}
