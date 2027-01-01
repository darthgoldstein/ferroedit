//! The message over the cursor (`MessageController`'s widget) and the
//! empty editor's placeholder, in Rust via `web-sys`.

use wasm_bindgen::prelude::*;
use web_sys::HtmlElement;

use crate::view::el;

/// The node of a message widget: the text between the two anchors.
#[wasm_bindgen(js_name = messageNode)]
pub fn message_node(text: &str) -> Result<HtmlElement, JsValue> {
    let node = el("div", "monaco-editor-overlaymessage fadeIn");
    node.style().set_property("margin-left", "-6px")?;
    let body = el("div", "message");
    body.set_text_content(Some(text));
    for child in [el("div", "anchor top"), body, el("div", "anchor below")] {
        node.append_child(&child)?;
    }
    Ok(node)
}

/// Where the placeholder goes and what it shows (empty unless the model
/// is).
#[wasm_bindgen(js_name = placeholderNode)]
pub fn placeholder_node(
    node: Option<HtmlElement>,
    root: &HtmlElement,
    text: &str,
    left: f64,
    width: f64,
    font_family: &str,
    font_size: f64,
    line_height: f64,
) -> Result<HtmlElement, JsValue> {
    let node = match node {
        Some(node) => node,
        None => {
            let node = el("div", "editorPlaceholder");
            node.style().set_property("position", "absolute")?;
            node.style().set_property("pointer-events", "none")?;
            root.append_child(&node)?;
            node
        }
    };
    node.set_text_content(Some(text));
    let style = node.style();
    for (name, value) in [
        ("display", "block".to_string()),
        ("left", format!("{left}px")),
        ("width", format!("{width}px")),
        ("top", "0px".to_string()),
        ("font-family", font_family.to_string()),
        ("font-size", format!("{font_size}px")),
        ("line-height", format!("{line_height}px")),
    ] {
        style.set_property(name, &value)?;
    }
    Ok(node)
}
