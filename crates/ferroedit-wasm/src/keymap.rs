//! The editor's own keybindings for JavaScript. A key's `mods` are
//! Ctrl 1, Meta 2, Alt 4 and Shift 8. Actions are strings: '' for none,
//! a name, or `trigger:`, `move:` or `select:` and a command id.

use ferroedit_core::keymap as km;
use wasm_bindgen::prelude::*;

fn key<'a>(key: &'a str, code: &'a str, mods: u8) -> km::Key<'a> {
    km::Key {
        key,
        code,
        ctrl: mods & 1 != 0,
        meta: mods & 2 != 0,
        alt: mods & 4 != 0,
        shift: mods & 8 != 0,
    }
}

fn action(act: km::Act) -> String {
    match act {
        km::Act::Pass => String::new(),
        km::Act::Taken => "taken".into(),
        km::Act::Trigger(id) => format!("trigger:{id}"),
        km::Act::Move(id, false) => format!("move:{id}"),
        km::Act::Move(id, true) => format!("select:{id}"),
        km::Act::Format => "format".into(),
        km::Act::Undo => "undo".into(),
        km::Act::Redo => "redo".into(),
        km::Act::Enter => "enter".into(),
        km::Act::Tab => "tab".into(),
        km::Act::Outdent => "outdent".into(),
        km::Act::DeleteLeft => "deleteLeft".into(),
        km::Act::DeleteRight => "deleteRight".into(),
        km::Act::Escape => "escape".into(),
        km::Act::ShowPostEdit => "showPostEdit".into(),
        km::Act::ClearPostEdit => "clearPostEdit".into(),
    }
}

#[wasm_bindgen(js_name = Keymap)]
#[derive(Default)]
pub struct Keymap(km::Keymap);

#[wasm_bindgen(js_class = Keymap)]
impl Keymap {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Keymap {
        Keymap::default()
    }

    #[wasm_bindgen(getter, js_name = chordPending)]
    pub fn chord_pending(&self) -> bool {
        self.0.chord_pending()
    }

    /// The chords and fold shortcuts; `undefined` ends the key's
    /// handling.
    #[allow(clippy::too_many_arguments)]
    pub fn chord(&mut self, name: &str, code: &str, mods: u8, mac: bool, linux: bool) -> Option<String> {
        self.0.chord(key(name, code, mods), km::Platform { mac, linux }).map(action)
    }
}

#[wasm_bindgen(js_name = postEditKey)]
pub fn post_edit_key(name: &str, code: &str, mods: u8) -> String {
    action(km::Keymap::post_edit(key(name, code, mods)))
}

#[wasm_bindgen(js_name = functionKey)]
pub fn function_key(name: &str, code: &str, mods: u8, occurrences: bool) -> String {
    action(km::Keymap::function_keys(key(name, code, mods), occurrences))
}

#[wasm_bindgen(js_name = defaultKey)]
pub fn default_key(name: &str, code: &str, mods: u8, mac: bool, linux: bool) -> String {
    action(km::Keymap::default_key(key(name, code, mods), km::Platform { mac, linux }))
}
