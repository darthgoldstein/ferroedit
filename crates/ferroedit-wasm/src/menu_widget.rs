//! The shell's popup menus (the context menu and the inlay-hint and
//! code-lens pickers), the unicode-highlight banner and the post-paste
//! widgets, in Rust via `web-sys`. One menu shows at a time.

use std::cell::RefCell;

use serde::Deserialize;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Event, EventTarget, HtmlElement, KeyboardEvent, Node};

use crate::view::el;
use ferroedit_core::context_menu::{self, Abilities, Item};

const PANEL: &str = "background:var(--vscode-menu-background,#252526);\
color:var(--vscode-menu-foreground,#ccc);\
border:1px solid var(--vscode-menu-border,#454545);padding:4px 0;min-width:180px;";
const SELECTED: &str = "var(--vscode-menu-selectionBackground,#04395e)";

#[derive(Deserialize, Default)]
#[serde(default)]
struct Entry {
    label: String,
    /// What `done` is given when this entry is picked.
    key: Option<String>,
    keybinding: Option<String>,
    submenu: Vec<Entry>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Spec {
    x: f64,
    y: f64,
    /// Rows with their keybinding at the end (the context menu).
    flex: bool,
    placeholder: Option<String>,
    items: Vec<Entry>,
}

type Listeners = Vec<Closure<dyn FnMut(Event)>>;

/// The last menu's listeners, and the one on the document. They live
/// until the next menu replaces them.
#[derive(Default)]
struct Open {
    listeners: Listeners,
    outside: Option<Closure<dyn FnMut(Event)>>,
}

thread_local! {
    static OPEN: RefCell<Open> = RefCell::default();
}

fn document() -> web_sys::Document {
    web_sys::window().unwrap().document().unwrap()
}

fn stop_watching_outside(outside: &Closure<dyn FnMut(Event)>) {
    let _ = document().remove_event_listener_with_callback_and_bool(
        "mousedown",
        outside.as_ref().unchecked_ref(),
        true,
    );
}

fn listen(
    target: &EventTarget,
    kind: &str,
    listeners: &mut Listeners,
    run: impl FnMut(Event) + 'static,
) {
    let closure = Closure::<dyn FnMut(Event)>::new(run);
    let _ = target.add_event_listener_with_callback(kind, closure.as_ref().unchecked_ref());
    listeners.push(closure);
}

/// Removes the menu and tells the shell what was picked (`null` for
/// Escape).
fn finish(menu: &HtmlElement, done: &js_sys::Function, key: Option<&str>) {
    menu.remove();
    let key = key.map_or(JsValue::NULL, JsValue::from_str);
    if let Err(error) = done.call1(&JsValue::NULL, &key) {
        wasm_bindgen::throw_val(error);
    }
}

fn row(
    parent: &HtmlElement,
    entry: &Entry,
    flex: bool,
    menu: &HtmlElement,
    done: &js_sys::Function,
    listeners: &mut Listeners,
) {
    let item = el("div", "monaco-menu-item");
    item.style().set_css_text(if flex {
        "padding:4px 24px;cursor:pointer;display:flex;justify-content:space-between;gap:24px;position:relative;"
    } else {
        "padding:4px 24px;cursor:pointer;"
    });
    let text = el("span", "");
    text.set_text_content(Some(&entry.label));
    let _ = item.append_child(&text);
    if let Some(keybinding) = &entry.keybinding {
        let keys = el("span", "monaco-keybinding");
        keys.set_text_content(Some(keybinding));
        let _ = item.append_child(&keys);
    }
    let has_submenu = !entry.submenu.is_empty();
    if has_submenu {
        let arrow = el("span", "");
        arrow.set_text_content(Some("›"));
        let _ = item.append_child(&arrow);
        let sub = el("div", "ferroedit-context-submenu monaco-menu-container");
        sub.style()
            .set_css_text(&format!("position:absolute;left:100%;top:0;z-index:1001;{PANEL}display:none;"));
        for child in &entry.submenu {
            row(&sub, child, flex, menu, done, listeners);
        }
        let _ = item.append_child(&sub);
        for (kind, display) in [("mouseenter", "block"), ("mouseleave", "none")] {
            let sub = sub.clone();
            listen(&item, kind, listeners, move |_| {
                let _ = sub.style().set_property("display", display);
            });
        }
    }
    for (kind, background) in [("mouseenter", SELECTED), ("mouseleave", "")] {
        let target = item.clone();
        listen(&item, kind, listeners, move |_| {
            let _ = target.style().set_property("background", background);
        });
    }
    if !has_submenu {
        let (menu, done, key) = (menu.clone(), done.clone(), entry.key.clone());
        listen(&item, "mousedown", listeners, move |event| {
            event.prevent_default();
            finish(&menu, &done, key.as_deref());
        });
    }
    let _ = parent.append_child(&item);
}

/// Shows the menu of `spec` in `parent`, replacing any open one.
/// `done` runs with the picked entry's key, or `null` on Escape.
#[wasm_bindgen(js_name = showMenu)]
pub fn show_menu(parent: &HtmlElement, spec: JsValue, done: js_sys::Function) -> Result<(), JsValue> {
    let spec: Spec = serde_wasm_bindgen::from_value(spec)?;
    if let Ok(Some(old)) = document().query_selector(".ferroedit-context-menu") {
        old.remove();
    }
    let menu = el("div", "ferroedit-context-menu monaco-menu-container");
    menu.style().set_css_text(&format!(
        "position:fixed;left:{}px;top:{}px;z-index:1000;{PANEL}font-size:13px;",
        spec.x, spec.y
    ));
    let mut listeners = Listeners::new();
    if let Some(placeholder) = spec.placeholder.as_deref().filter(|text| !text.is_empty()) {
        let head = el("div", "monaco-menu-item");
        head.style().set_css_text("padding:4px 24px;opacity:0.7;");
        head.set_text_content(Some(placeholder));
        let _ = menu.append_child(&head);
    }
    for entry in &spec.items {
        row(&menu, entry, spec.flex, &menu, &done, &mut listeners);
    }
    menu.set_tab_index(-1);
    // The pickers sit inside the editor: a press in one is not one on
    // the text under it.
    if !spec.flex {
        listen(&menu, "mousedown", &mut listeners, |event| event.stop_propagation());
    }
    {
        let (target, done) = (menu.clone(), done.clone());
        listen(&menu, "keydown", &mut listeners, move |event| {
            if event.dyn_ref::<KeyboardEvent>().is_some_and(|key| key.key() == "Escape") {
                event.prevent_default();
                finish(&target, &done, None);
            }
        });
    }
    parent.append_child(&menu)?;
    let _ = menu.focus();
    let watched = menu.clone();
    let outside = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
        let target = event.target().and_then(|target| target.dyn_into::<Node>().ok());
        if !watched.contains(target.as_ref()) {
            watched.remove();
            OPEN.with(|open| {
                if let Some(outside) = &open.borrow().outside {
                    stop_watching_outside(outside);
                }
            });
        }
    });
    document().add_event_listener_with_callback_and_bool(
        "mousedown",
        outside.as_ref().unchecked_ref(),
        true,
    )?;
    OPEN.with(|open| {
        let old = open.replace(Open { listeners, outside: Some(outside) });
        if let Some(outside) = &old.outside {
            stop_watching_outside(outside);
        }
        drop(old.listeners);
    });
    Ok(())
}

/// The context menu's entries for what the editor can do, in
/// `showMenu`'s shape.
#[wasm_bindgen(js_name = contextMenuItems)]
pub fn context_menu_items(can: JsValue, is_mac: bool) -> Result<JsValue, JsValue> {
    #[derive(Deserialize, Default)]
    #[serde(default, rename_all = "camelCase")]
    struct Can {
        definition: bool,
        declaration: bool,
        type_definition: bool,
        implementation: bool,
        references: bool,
        symbols: bool,
        read_only: bool,
        rename: bool,
        format_document: bool,
        format_selection: bool,
        code_actions: bool,
    }
    let can: Can = serde_wasm_bindgen::from_value(can)?;
    let abilities = Abilities {
        definition: can.definition,
        declaration: can.declaration,
        type_definition: can.type_definition,
        implementation: can.implementation,
        references: can.references,
        symbols: can.symbols,
        read_only: can.read_only,
        rename: can.rename,
        format_document: can.format_document,
        format_selection: can.format_selection,
        code_actions: can.code_actions,
    };
    fn entry(item: &Item) -> serde_json::Value {
        serde_json::json!({
            "label": item.label,
            "key": item.command,
            "keybinding": item.keybinding,
            "submenu": item.submenu.iter().map(entry).collect::<Vec<_>>(),
        })
    }
    let items: Vec<serde_json::Value> =
        context_menu::context_menu(abilities, is_mac).iter().map(entry).collect();
    Ok(crate::json_to_js(&serde_json::Value::Array(items)))
}

const BANNER: &str = "position:absolute;top:0;left:0;right:0;z-index:30;\
display:flex;overflow:visible;height:26px;\
background:var(--vscode-banner-background,#04395e);\
color:var(--vscode-banner-foreground,#fff);";

/// The banner's message for the three counts of a document with too
/// many characters to highlight.
#[wasm_bindgen(js_name = unicodeBannerMessage)]
pub fn unicode_banner_message(ambiguous: u32, invisible: u32, non_ascii: u32) -> String {
    banner_text(ambiguous, invisible, non_ascii).0.to_string()
}

fn banner_text(ambiguous: u32, invisible: u32, non_ascii: u32) -> (&'static str, &'static str) {
    ferroedit_core::misc::unicode_banner(ambiguous.into(), invisible.into(), non_ascii.into())
}

/// Puts the banner (`BannerController`) into `parent`; `closed` runs
/// on its close button.
#[wasm_bindgen(js_name = showUnicodeBanner)]
pub fn show_unicode_banner(
    parent: &HtmlElement,
    ambiguous: u32,
    invisible: u32,
    non_ascii: u32,
    closed: js_sys::Function,
) -> Result<HtmlElement, JsValue> {
    let (message, action) = banner_text(ambiguous, invisible, non_ascii);
    let banner = el("div", "editor-banner");
    banner.set_tab_index(0);
    banner.set_attribute("aria-label", message)?;
    banner.style().set_css_text(BANNER);
    let icon = el("div", "icon-container");
    icon.set_attribute("aria-hidden", "true")?;
    icon.append_child(&el("div", "codicon codicon-warning"))?;
    let text = el("div", "message-container");
    text.set_attribute("aria-hidden", "true")?;
    let span = el("span", "");
    span.set_text_content(Some(message));
    text.append_child(&span)?;
    let actions = el("div", "message-actions-container");
    let link = el("a", "monaco-link");
    link.set_text_content(Some(action));
    actions.append_child(&link)?;
    let action_container = el("div", "action-container");
    let close = el("a", "action-label codicon codicon-close");
    close.set_title("Close Banner");
    close.style().set_property("cursor", "pointer")?;
    // Owned by the element: it goes when the banner does.
    let on_close = Closure::<dyn FnMut()>::new(move || {
        if let Err(error) = closed.call0(&JsValue::NULL) {
            wasm_bindgen::throw_val(error);
        }
    })
    .into_js_value();
    close.add_event_listener_with_callback("click", on_close.unchecked_ref())?;
    action_container.append_child(&close)?;
    for part in [&icon, &text, &actions, &action_container] {
        banner.append_child(part)?;
    }
    parent.append_child(&banner)?;
    Ok(banner)
}

#[wasm_bindgen(js_name = unicodeExcludeOptions)]
pub fn unicode_exclude_options(
    code_point: u32,
    reason: Option<u32>,
    locales: Vec<String>,
    in_string: bool,
    in_comment: bool,
) -> Vec<String> {
    ferroedit_core::misc::unicode_exclude_options(
        code_point,
        reason.map(i64::from),
        &locales,
        in_string,
        in_comment,
    )
}

/// `PostEditWidget`'s button, for a paste or a drop.
#[wasm_bindgen(js_name = postEditButton)]
pub fn post_edit_button(paste: bool, is_mac: bool) -> Result<HtmlElement, JsValue> {
    let node = el("div", "post-edit-widget");
    let button = el("a", "monaco-button");
    button.set_attribute("role", "button")?;
    let label = if paste { "Show paste options..." } else { "Show drop options..." };
    let keys = if is_mac { "⌘." } else { "Ctrl+." };
    button.set_title(&format!("{label} ({keys})"));
    button.append_child(&el("span", "codicon codicon-insert"))?;
    node.append_child(&button)?;
    Ok(node)
}

/// The list of the edits a paste or drop could have made, the applied
/// one checked. `picked` runs with the row clicked.
#[wasm_bindgen(js_name = postEditSelector)]
pub fn post_edit_selector(
    titles: Vec<String>,
    active: usize,
    picked: js_sys::Function,
) -> Result<HtmlElement, JsValue> {
    let node = el("div", "action-widget");
    for (index, title) in titles.iter().enumerate() {
        let row = el("div", "monaco-list-row");
        let check = if index == active { "check" } else { "blank" };
        row.append_child(&el("span", &format!("codicon codicon-{check}")))?;
        let label = el("span", "");
        label.set_text_content(Some(title));
        row.append_child(&label)?;
        let picked = picked.clone();
        // Owned by the row: it goes when the list does.
        let click = Closure::<dyn FnMut()>::new(move || {
            if let Err(error) = picked.call1(&JsValue::NULL, &JsValue::from_f64(index as f64)) {
                wasm_bindgen::throw_val(error);
            }
        })
        .into_js_value();
        row.add_event_listener_with_callback("click", click.unchecked_ref())?;
        node.append_child(&row)?;
    }
    Ok(node)
}
