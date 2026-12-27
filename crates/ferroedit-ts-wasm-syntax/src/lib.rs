//! What the TypeScript worker answers without type checking: syntax errors, the outline and
//! formatting. It is a module of its own, so that a session that never asks for types never loads
//! the checker.

mod json;

use js_sys::{Function, JsString};
use ferroedit_ts_services::{formatting, navigation, syntactic};
use ferroedit_ts_syntax::ast::Tree;
use ferroedit_ts_syntax::diagnostic::Diagnostic;
use ferroedit_ts_syntax::{parse_source_file, ModuleDetection, ParseOptions};
use wasm_bindgen::prelude::*;

fn units(text: &JsString) -> Vec<u16> {
    text.iter().collect()
}

/// `detection` is 1 for `moduleDetection: legacy`, 3 for `force`, 4 for `auto` under `react-jsx`,
/// and anything else for `auto`.
fn parse(file_name: &str, text: &[u16], script_kind: u8, language_version: u32, detection: u8) -> Tree {
    let module_detection = match detection {
        1 => ModuleDetection::Syntax,
        3 => ModuleDetection::Force,
        auto => ModuleDetection::Auto { react_jsx: auto == 4 },
    };
    parse_source_file(file_name, text, ParseOptions { script_kind, language_version, module_detection })
}

fn diagnostic(d: &Diagnostic, file_name: &[u16], out: &mut String) {
    out.push_str(&format!("{{\"start\":{},\"length\":{},\"code\":{},\"category\":{},\"messageText\":", d.start, d.length, d.code, d.category));
    json::string(&d.message, out);
    out.push_str(",\"file\":{\"fileName\":");
    json::string(file_name, out);
    out.push('}');
    if !d.related.is_empty() {
        out.push_str(",\"relatedInformation\":");
        json::array(&d.related, out, |related, out| diagnostic(related, file_name, out));
    }
    out.push('}');
}

/// `getSyntacticDiagnostics`.
#[wasm_bindgen(js_name = syntacticDiagnostics)]
pub fn syntactic_diagnostics(file_name: &str, text: &JsString, script_kind: u8, language_version: u32, detection: u8, experimental_decorators: bool) -> String {
    let text = units(text);
    let tree = parse(file_name, &text, script_kind, language_version, detection);
    let name: Vec<u16> = file_name.encode_utf16().collect();
    let mut out = String::new();
    json::array(&syntactic::syntactic_diagnostics(&tree, &text, experimental_decorators), &mut out, |d, out| diagnostic(d, &name, out));
    out
}

fn span(start: i64, length: i64, out: &mut String) {
    out.push_str(&format!("{{\"start\":{start},\"length\":{length}}}"));
}

fn navigation_item(item: &navigation::NavigationTree, out: &mut String) {
    out.push_str("{\"text\":");
    json::string(&item.text, out);
    out.push_str(&format!(",\"kind\":\"{}\",\"kindModifiers\":\"{}\",\"spans\":", item.kind, item.kind_modifiers));
    json::array(&item.spans, out, |&(start, length), out| span(start, length, out));
    if let Some((start, length)) = item.name_span {
        out.push_str(",\"nameSpan\":");
        span(start, length, out);
    }
    if let Some(children) = &item.child_items {
        out.push_str(",\"childItems\":");
        json::array(children, out, navigation_item);
    }
    out.push('}');
}

/// `getNavigationTree`. `compare` is the host's `Intl.Collator` comparison.
#[wasm_bindgen(js_name = navigationTree)]
pub fn navigation_tree(file_name: &str, text: &JsString, script_kind: u8, language_version: u32, detection: u8, compare: &Function) -> String {
    let text = units(text);
    let mut tree = parse(file_name, &text, script_kind, language_version, detection);
    let collator = |a: &[u16], b: &[u16]| {
        let a = JsString::from_char_code(a);
        let b = JsString::from_char_code(b);
        let order = compare.call2(&JsValue::NULL, &a, &b).ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
        order.total_cmp(&0.0)
    };
    let mut out = String::new();
    navigation_item(&navigation::navigation_tree(&mut tree, &text, file_name, &collator), &mut out);
    out
}

/// The formatting requests. `key` is `document`, `selection`, or the typed character; `settings` is
/// the `FormatCodeSettings` as name and value lines, a tab between them.
#[wasm_bindgen(js_name = formattingEdits)]
#[allow(clippy::too_many_arguments)]
pub fn formatting_edits(
    file_name: &str,
    text: &JsString,
    script_kind: u8,
    language_version: u32,
    detection: u8,
    key: &str,
    start: usize,
    end: usize,
    settings: Vec<String>,
) -> String {
    let text = units(text);
    let mut tree = parse(file_name, &text, script_kind, language_version, detection);
    let mut options = formatting::Settings::default();
    for pair in settings.chunks_exact(2) {
        options.set(&pair[0], &pair[1]);
    }
    let edits = match key {
        "document" => formatting::format_document(&mut tree, &text, &options),
        "selection" => formatting::format_selection(&mut tree, &text, start, end, &options),
        typed => formatting::format_after_keystroke(&mut tree, &text, start, typed, &options),
    };
    let mut out = String::new();
    json::array(&edits, &mut out, |edit, out| {
        out.push_str("{\"span\":");
        span(edit.start as i64, edit.length as i64, out);
        out.push_str(",\"newText\":");
        json::string(&edit.new_text, out);
        out.push('}');
    });
    out
}
