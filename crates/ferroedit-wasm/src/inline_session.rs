//! The wasm face of `ferroedit_core::inline_session`: one editor's inline
//! completions. It reads the model of the editor it is given, keeps what is
//! shown, and draws the ghost text and inline edit widgets. The shell keeps
//! the providers, their lists and item objects, timers, edits and callbacks.

use ferroedit_core::inline_completions::InlineSuggestOptions;
use ferroedit_core::inline_session::{
    self as core, Cursors, Doc, FetchKey, Fetched, Ghost, Hint, Item, ProviderGroup, Span, Suggested,
};
use js_sys::{Array, Function, Reflect};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

use crate::{current_token_theme, js_to_json, json_to_js, FerroeditEditor, MONARCH};

fn property(value: &JsValue, key: &str) -> JsValue {
    if value.is_object() {
        Reflect::get(value, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
    } else {
        JsValue::UNDEFINED
    }
}

fn number(value: &JsValue, key: &str) -> i64 {
    property(value, key).as_f64().unwrap_or(0.0) as i64
}

fn text(value: &JsValue, key: &str) -> Option<String> {
    property(value, key).as_string()
}

fn span(value: &JsValue) -> Span {
    (
        number(value, "startLineNumber"),
        number(value, "startColumn"),
        number(value, "endLineNumber"),
        number(value, "endColumn"),
    )
}

fn text_edit(value: &JsValue) -> ferroedit_core::inline_completions::TextEdit {
    let (start_line, start_column, end_line, end_column) = span(value);
    ferroedit_core::inline_completions::TextEdit {
        start_line,
        start_column,
        end_line,
        end_column,
        text: text(value, "text").unwrap_or_default(),
    }
}

/// The model of the editor, as the session reads it.
struct EditorDoc<'a>(&'a FerroeditEditor);

impl Doc for EditorDoc<'_> {
    fn line_content(&self, line: i64) -> String {
        if line < 1 {
            return String::new();
        }
        self.0
            .ed()
            .model()
            .line_content_units(line as usize)
            .map(|units| String::from_utf16_lossy(&units))
            .unwrap_or_default()
    }

    fn value_in_range(&self, (start_line, start_column, end_line, end_column): Span) -> String {
        use ferroedit_core::{Position, Range};
        let at = |line: i64, column: i64| Position::new(line.max(1) as usize, column.max(1) as usize);
        let editor = self.0.ed();
        let model = editor.model();
        let range = model.validate_range(Range::new(at(start_line, start_column), at(end_line, end_column)));
        String::from_utf16_lossy(&model.value_in_range_units(range)).replace("\r\n", "\n")
    }
}

/// The selections as `(anchor, cursor)`, the first one first.
fn cursors(editor: &FerroeditEditor) -> Vec<Cursors> {
    editor
        .ed()
        .selections()
        .into_iter()
        .map(|s| {
            let spot = |p: ferroedit_core::Position| (p.line as i64, p.column as i64);
            (spot(s.anchor), spot(s.active))
        })
        .collect()
}

fn cursor(selections: &[Cursors]) -> (i64, i64) {
    selections.first().map_or((1, 1), |s| s.1)
}

/// The colorizer's tokens of one line, as `(text, class)`.
pub(crate) fn line_tokens(line: &str, language_id: &str) -> Vec<(String, String)> {
    let units: Vec<u16> = line.encode_utf16().collect();
    let Ok(theme) = current_token_theme() else { return Vec::new() };
    let html = MONARCH.with(|reg| ferroedit_core::colorize::colorize(reg, &theme, &units, language_id, 4.0));
    // Read the spans back; the colorizer escapes the text.
    let html = String::from_utf16_lossy(&html.unwrap_or_default());
    let mut spans = Vec::new();
    let mut rest = html.as_str();
    while let Some(start) = rest.find("<span class=\"") {
        rest = &rest[start + 13..];
        let Some(class_end) = rest.find('"') else { break };
        let class = rest[..class_end].to_string();
        let Some(content_start) = rest.find('>') else { break };
        rest = &rest[content_start + 1..];
        let Some(content_end) = rest.find("</span>") else { break };
        let content = rest[..content_end]
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&amp;", "&")
            .replace("&nbsp;", "\u{a0}");
        rest = &rest[content_end + 7..];
        if !content.is_empty() {
            spans.push((content, class));
        }
    }
    spans
}

fn array(values: Vec<Value>) -> JsValue {
    json_to_js(&Value::Array(values))
}

#[wasm_bindgen]
#[derive(Default)]
pub struct InlineSession {
    session: core::Session,
    options: InlineSuggestOptions,
    ghost: Option<Ghost>,
    plan: Option<Value>,
    widget_created: bool,
}

#[wasm_bindgen]
impl InlineSession {
    #[wasm_bindgen(constructor)]
    pub fn new() -> InlineSession {
        InlineSession::default()
    }

    /// The `inlineSuggest` option as it is now.
    #[wasm_bindgen(js_name = setOptions)]
    pub fn set_options(&mut self, value: JsValue) {
        self.options = InlineSuggestOptions::validate(js_to_json(&value).as_ref());
    }

    // -- State -------------------------------------------------------------

    #[wasm_bindgen(getter)]
    pub fn active(&self) -> bool {
        self.session.active
    }

    #[wasm_bindgen(setter)]
    pub fn set_active(&mut self, active: bool) {
        self.session.active = active;
    }

    #[wasm_bindgen(getter, js_name = lastTriggerKind)]
    pub fn last_trigger_kind(&self) -> Option<u8> {
        self.session.last_trigger_kind
    }

    #[wasm_bindgen(getter, js_name = suppressSuggestions)]
    pub fn suppress_suggestions(&self) -> bool {
        self.session.suppress_suggestions
    }

    #[wasm_bindgen(getter)]
    pub fn accepting(&self) -> bool {
        self.session.accepting
    }

    #[wasm_bindgen(setter)]
    pub fn set_accepting(&mut self, accepting: bool) {
        self.session.accepting = accepting;
    }

    #[wasm_bindgen(getter, js_name = acceptingPartially)]
    pub fn accepting_partially(&self) -> bool {
        self.session.accepting_partially
    }

    #[wasm_bindgen(setter, js_name = acceptingPartially)]
    pub fn set_accepting_partially(&mut self, accepting: bool) {
        self.session.accepting_partially = accepting;
    }

    #[wasm_bindgen(getter, js_name = quickWaiting)]
    pub fn quick_waiting(&self) -> bool {
        self.session.quick_waiting
    }

    #[wasm_bindgen(setter, js_name = quickWaiting)]
    pub fn set_quick_waiting(&mut self, waiting: bool) {
        self.session.quick_waiting = waiting;
    }

    #[wasm_bindgen(setter, js_name = inAcceptFlow)]
    pub fn set_in_accept_flow(&mut self, flow: bool) {
        self.session.in_accept_flow = flow;
    }

    #[wasm_bindgen(setter, js_name = menuOpen)]
    pub fn set_menu_open(&mut self, open: bool) {
        self.session.menu_open = open;
    }

    /// The number of the shown inline edit, or -1.
    #[wasm_bindgen(getter, js_name = editItem)]
    pub fn edit_item(&self) -> i32 {
        self.session.edit_item.map_or(-1, |id| id as i32)
    }

    #[wasm_bindgen(getter, js_name = planTabAction)]
    pub fn plan_tab_action(&self) -> Option<String> {
        self.plan.as_ref().and_then(|p| p["tabAction"].as_str().map(str::to_string))
    }

    // -- Fetching ----------------------------------------------------------

    /// Of `[groupId, excludesGroupIds]` entries, those to ask.
    pub fn available(&self, providers: Array) -> Vec<u32> {
        let groups: Vec<ProviderGroup> = providers
            .iter()
            .map(|entry| {
                let entry: Array = entry.unchecked_into();
                let excludes = entry.get(1);
                ProviderGroup {
                    group_id: entry.get(0).as_string(),
                    excludes: if excludes.is_object() {
                        js_sys::Array::from(&excludes).iter().filter_map(|v| v.as_string()).collect()
                    } else {
                        Vec::new()
                    },
                }
            })
            .collect();
        core::available_providers(&groups, &self.options.experimental_suppress_inline_suggestions)
            .into_iter()
            .map(|i| i as u32)
            .collect()
    }

    pub fn answered(&self, version: f64, line: f64, column: f64, explicit: bool, selected: &str) -> bool {
        self.session.answered(&key(version, line, column, explicit, selected))
    }

    #[wasm_bindgen(js_name = beginFetch)]
    pub fn begin_fetch(&mut self) -> u32 {
        self.session.begin_fetch()
    }

    #[wasm_bindgen(js_name = isCurrent)]
    pub fn is_current(&self, seq: u32) -> bool {
        self.session.is_current(seq)
    }

    #[wasm_bindgen(js_name = forgetFetch)]
    pub fn forget_fetch(&mut self) {
        self.session.forget_fetch();
    }

    #[wasm_bindgen(js_name = suggestChanged)]
    pub fn suggest_changed(&mut self, edit: JsValue, version: f64) -> bool {
        self.session.suggest_changed(&text_edit(&edit), version as i64)
    }

    /// `toInlineSuggestData`: keeps one provider item and answers its
    /// number, or -1 when the item is not valid.
    #[wasm_bindgen(js_name = addItem)]
    #[allow(clippy::too_many_arguments)]
    pub fn add_item(
        &mut self,
        editor: &FerroeditEditor,
        line: f64,
        column: f64,
        source: JsValue,
        default_range: JsValue,
        language_id: &str,
        cross_file: bool,
        display_name: String,
    ) -> i32 {
        let doc = EditorDoc(editor);
        let given = property(&source, "range");
        let mut range = span(if given.is_object() { &given } else { &default_range });
        let jump = property(&source, "jumpToPosition");
        let insert = property(&source, "insertText");
        let complete = property(&source, "completeBracketPairs").is_truthy();
        let mut insert_text = String::new();
        let mut snippet = None;
        let mut jump_to = None;
        // Closes the brackets the text leaves open, over what is there.
        let mut completed = |proposed: String, range: &mut Span| {
            if !complete {
                return proposed;
            }
            let line = doc.line_content(range.0);
            let prefix: Vec<u16> = line.encode_utf16().take((range.1 - 1).max(0) as usize).collect();
            let fixed = crate::inline_fix_brackets(&proposed, language_id, &String::from_utf16_lossy(&prefix));
            range.3 += fixed.encode_utf16().count() as i64 - proposed.encode_utf16().count() as i64;
            fixed
        };
        if !jump.is_undefined() {
            let at = (number(&jump, "lineNumber"), number(&jump, "column"));
            jump_to = Some(at);
            range = (at.0, at.1, at.0, at.1);
        } else if !insert.is_undefined() {
            if let Some(plain) = insert.as_string() {
                insert_text = completed(plain, &mut range);
            } else if let Some(template) = text(&insert, "snippet") {
                let template = completed(template, &mut range);
                let (expanded, placeholders) = crate::expand_snippet_text(&template);
                insert_text = expanded;
                if placeholders {
                    snippet = Some(template);
                }
            } else {
                return -1;
            }
        } else if !property(&source, "hint").is_truthy() {
            return -1;
        }
        let hint = property(&source, "hint");
        let warning = property(&source, "warning");
        let show_range = property(&source, "showRange");
        let mut item = Item::new(ferroedit_core::inline_completions::TextEdit {
            start_line: range.0,
            start_column: range.1,
            end_line: range.2,
            end_column: range.3,
            text: insert_text,
        });
        item.jump_to = jump_to;
        item.hint_only = insert.is_undefined() && jump_to.is_none();
        item.cross_file = cross_file;
        item.is_inline_edit = property(&source, "isInlineEdit").is_truthy();
        item.show_inline_edit_menu = property(&source, "showInlineEditMenu").is_truthy();
        item.show_range = show_range.is_truthy().then(|| span(&show_range));
        item.snippet = snippet;
        item.hint = hint.is_truthy().then(|| {
            let range = property(&hint, "range");
            Hint {
                start_line: range.is_object().then(|| number(&range, "startLineNumber")),
                content: text(&hint, "content").unwrap_or_default(),
                style: number(&hint, "style"),
            }
        });
        item.warning = warning.is_truthy().then(|| {
            let message = property(&warning, "message");
            message.as_string().or_else(|| text(&message, "value")).unwrap_or_default()
        });
        item.display_name = display_name;
        self.session.add_item(&doc, (line as i64, column as i64), item) as i32
    }

    /// An item's edit, jump position and snippet, as they are now.
    pub fn edit(&self, id: u32) -> JsValue {
        self.session.item(id).map_or(JsValue::NULL, |item| json_to_js(&core::edit_json(&item.edit)))
    }

    #[wasm_bindgen(js_name = jumpPosition)]
    pub fn jump_position(&self, id: u32) -> JsValue {
        match self.session.item(id).and_then(|item| item.jump_to) {
            Some((line, column)) => json_to_js(&json!({ "lineNumber": line, "column": column })),
            None => JsValue::NULL,
        }
    }

    pub fn snippet(&self, id: u32) -> Option<String> {
        self.session.item(id).and_then(|item| item.snippet.clone())
    }

    #[wasm_bindgen(js_name = isEdit)]
    pub fn is_edit(&self, id: u32) -> bool {
        self.session.item(id).is_some_and(Item::is_edit)
    }

    #[wasm_bindgen(js_name = isHintOnly)]
    pub fn is_hint_only(&self, id: u32) -> bool {
        self.session.item(id).is_some_and(|item| item.hint_only)
    }

    #[wasm_bindgen(js_name = visibleAtFetch)]
    pub fn visible_at_fetch(&self, id: u32) -> bool {
        self.session.item(id).is_some_and(|item| item.visible_at_fetch)
    }

    /// `[partialCount, partialCharacters, partialRatio]`.
    pub fn partial(&self, id: u32) -> Vec<f64> {
        self.session.item(id).map_or_else(
            || vec![0.0; 3],
            |item| vec![f64::from(item.partial_count), f64::from(item.partial_characters), item.partial_ratio],
        )
    }

    pub fn release(&mut self, ids: Vec<u32>) {
        self.session.release(&ids);
    }

    #[wasm_bindgen(js_name = clearItems)]
    pub fn clear_items(&mut self) {
        self.session.clear_items();
    }

    /// Takes the answer of a fetch. `lists` holds `[numbers,
    /// suppressSuggestions]` in the order the providers answered.
    #[allow(clippy::too_many_arguments)]
    pub fn take(
        &mut self,
        editor: &FerroeditEditor,
        version: f64,
        line: f64,
        column: f64,
        explicit: bool,
        selected: &str,
        lists: Array,
        include_edits: bool,
        include_completions: bool,
    ) -> JsValue {
        let lists: Vec<Fetched> = lists
            .iter()
            .map(|entry| {
                let entry: Array = entry.unchecked_into();
                let suppress = entry.get(1);
                Fetched {
                    items: Array::from(&entry.get(0))
                        .iter()
                        .filter_map(|v| v.as_f64())
                        .map(|v| v as u32)
                        .collect(),
                    suppress_suggestions: (!suppress.is_undefined()).then(|| suppress.is_truthy()),
                }
            })
            .collect();
        let at = cursor(&cursors(editor));
        let taken = self.session.take(
            &EditorDoc(editor),
            at,
            key(version, line, column, explicit, selected),
            &lists,
            include_edits,
            include_completions,
        );
        json_to_js(&json!({ "lists": taken.lists, "dropped": taken.dropped }))
    }

    // -- What shows --------------------------------------------------------

    pub fn visible(&self, editor: &FerroeditEditor, id: u32) -> bool {
        self.session.visible(&EditorDoc(editor), cursor(&cursors(editor)), id)
    }

    #[wasm_bindgen(js_name = visibleItems)]
    pub fn visible_items(&self, editor: &FerroeditEditor) -> Vec<u32> {
        self.session.visible_items(&EditorDoc(editor), cursor(&cursors(editor)))
    }

    pub fn step(&mut self, editor: &FerroeditEditor, delta: i32) -> bool {
        self.session.step(&EditorDoc(editor), cursor(&cursors(editor)), i64::from(delta))
    }

    /// Computes what is shown now. `suggested` is null or `{edit,
    /// preview, previewMode}`; `blocked` holds while composing or in a
    /// snippet. Answers the ghost text or null.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        editor: &FerroeditEditor,
        suggested: JsValue,
        read_only: bool,
        blocked: bool,
        char_width: f64,
        room: f64,
    ) -> JsValue {
        let doc = EditorDoc(editor);
        let selections = cursors(editor);
        let suggested = suggested.is_object().then(|| Suggested {
            edit: text_edit(&property(&suggested, "edit")),
            preview: property(&suggested, "preview").is_truthy(),
            preview_mode: text(&suggested, "previewMode").unwrap_or_default(),
        });
        self.ghost = if read_only || blocked {
            None
        } else {
            self.session.ghost(&doc, &selections, &self.options, suggested.as_ref())
        };
        self.session.edit_item = if read_only {
            None
        } else {
            self.session.shown_edit(&doc, cursor(&selections), self.ghost.as_ref())
        };
        self.plan = self.session.edit_item.and_then(|id| {
            self.session.edit_plan(&doc, id, &selections, &self.options, char_width, room)
        });
        self.ghost.as_ref().map_or(JsValue::NULL, |g| json_to_js(&g.json()))
    }

    /// Nothing is shown: the editor has no model.
    pub fn hide(&mut self) {
        self.ghost = None;
        self.session.edit_item = None;
        self.plan = None;
    }

    /// No ghost text is drawn any more.
    #[wasm_bindgen(js_name = forgetGhost)]
    pub fn forget_ghost(&mut self) {
        self.ghost = None;
        self.session.forget_anchor();
    }

    /// The decorations of the ghost text, with what is reported about it.
    #[wasm_bindgen(js_name = ghostView)]
    pub fn ghost_view(&self, editor: &FerroeditEditor, language_id: &str) -> JsValue {
        let Some(ghost) = &self.ghost else { return JsValue::NULL };
        let warning = ghost.item.and_then(|id| self.session.item(id)).is_some_and(|i| i.warning.is_some());
        let start = cursors(editor).first().map_or(1, |&(a, b)| a.min(b).1);
        let view = core::ghost_view(&EditorDoc(editor), ghost, &self.options, warning, start, &|line| {
            line_tokens(line, language_id)
        });
        json_to_js(&json!({
            "decorations": view.decorations,
            "additionalLines": view.additional_lines,
            "class": view.class,
            "telemetry": view.telemetry,
        }))
    }

    /// The decorations of the shown inline edit.
    #[wasm_bindgen(js_name = editDecorations)]
    pub fn edit_decorations(&self, editor: &FerroeditEditor, language_id: &str) -> JsValue {
        let item = self.session.edit_item.and_then(|id| self.session.item(id));
        let (Some(item), Some(plan)) = (item, &self.plan) else { return array(Vec::new()) };
        array(core::edit_decorations(&EditorDoc(editor), item, plan, &|line| line_tokens(line, language_id)))
    }

    /// What `handleItemDidShow` is told about the shown inline edit.
    #[wasm_bindgen(js_name = editShown)]
    pub fn edit_shown(&self) -> JsValue {
        let item = self.session.edit_item.and_then(|id| self.session.item(id));
        let (Some(item), Some(plan)) = (item, &self.plan) else { return JsValue::NULL };
        let text = if item.jump_to.is_some() || item.hint_only {
            json!("")
        } else {
            plan["updatedInsertText"].clone()
        };
        json_to_js(&json!({
            "text": text,
            "lineCountModified": plan["modifiedLines"].as_array().map_or(0, Vec::len),
            "lineCountOriginal": (item.edit.end_line - item.edit.start_line + 1).max(1),
            "characterCountModified": plan["characterCountModified"],
            "characterCountOriginal": plan["characterCountOriginal"],
        }))
    }

    /// Where the cursor goes after the shown inline edit is accepted: the
    /// end of its last inner change.
    #[wasm_bindgen(js_name = editEnd)]
    pub fn edit_end(&self, id: u32) -> JsValue {
        let last = self.plan.as_ref().and_then(|p| p["inner"].as_array().and_then(|a| a.last()));
        let end = match last {
            Some(change) => (
                change["modifiedRange"]["endLineNumber"].as_i64().unwrap_or(1),
                change["modifiedRange"]["endColumn"].as_i64().unwrap_or(1),
            ),
            None => match self.session.item(id) {
                Some(item) => core::edit_end(&item.edit),
                None => return JsValue::NULL,
            },
        };
        json_to_js(&json!({ "lineNumber": end.0, "column": end.1 }))
    }

    /// Whether there is a toolbar, a line below the ghost text or an inline
    /// edit to draw, or a widget to take back.
    #[wasm_bindgen(js_name = needsWidget)]
    pub fn needs_widget(&self, with_ghost: bool, additional_lines: u32) -> bool {
        additional_lines > 0
            || (with_ghost && self.ghost.is_some() && self.options.show_toolbar == "always")
            || self.session.edit_item.is_some()
            || self.widget_created
    }

    #[wasm_bindgen(getter, js_name = widgetCreated)]
    pub fn widget_created(&self) -> bool {
        self.widget_created
    }

    /// The toolbar, the lines below the ghost text and the inline edit, as
    /// the view's `updateInlineWidget` takes them. `geometry` is
    /// `{rootLeft, rootTop, lineHeight, contentLeft, scrollLeft,
    /// fontFamily, fontSize, languageId, visibleRanges, filename,
    /// commands}`, and `caret(line, column)` answers a box.
    #[wasm_bindgen(js_name = widget)]
    #[allow(clippy::too_many_arguments)]
    pub fn widget(
        &mut self,
        editor: &FerroeditEditor,
        with_ghost: bool,
        additional_lines: JsValue,
        ghost_class: &str,
        geometry: JsValue,
        caret: &Function,
    ) -> String {
        let lines = js_to_json(&additional_lines).unwrap_or_else(|| json!([]));
        let ghost = self.ghost.clone().filter(|_| with_ghost);
        // `onHover` shows the toolbar in the hover, not here.
        let toolbar = ghost.is_some() && self.options.show_toolbar == "always";
        let edit = self.edit_sync(editor, &geometry, caret);
        let root = (float(&geometry, "rootLeft"), float(&geometry, "rootTop"));
        let line_height = float(&geometry, "lineHeight");
        let (mut left, mut top, mut toolbar_left, mut toolbar_top) = (0.0, 0.0, 0.0, 0.0);
        if let Some(ghost) = &ghost {
            left = float(&geometry, "contentLeft") - float(&geometry, "scrollLeft");
            top = caret_box(caret, ghost.line, 1).map_or(0.0, |b| b.1 - root.1 + line_height);
            let column = self.session.anchor_column(ghost);
            match caret_box(caret, ghost.line, column) {
                Some((x, y)) => {
                    toolbar_left = x - root.0;
                    toolbar_top = f64::max(0.0, y - root.1 - line_height - 8.0);
                }
                None => toolbar_left = left,
            }
        }
        let visible = self.visible_items(editor).len();
        let warning = ghost
            .as_ref()
            .and_then(|g| g.item)
            .and_then(|id| self.session.item(id))
            .and_then(|item| item.warning.clone())
            .unwrap_or_default();
        let family = if self.options.font_family == "default" {
            json!(text(&geometry, "fontFamily"))
        } else {
            json!(self.options.font_family)
        };
        let commands: Vec<Value> = Array::from(&property(&geometry, "commands"))
            .iter()
            .enumerate()
            .map(|(index, title)| json!({ "title": title.as_string().unwrap_or_default(), "index": index }))
            .collect();
        self.widget_created = true;
        json!({
            "additionalLines": lines,
            "ghostClass": ghost_class,
            "left": left,
            "top": top,
            "lineHeight": line_height,
            "fontFamily": family,
            "fontSize": float(&geometry, "fontSize"),
            "toolbarVisible": toolbar,
            "toolbarLeft": toolbar_left,
            "toolbarTop": toolbar_top,
            "countLabel": self.session.count_label(visible),
            "prevNextEnabled": visible > 1,
            "warning": warning,
            "commands": commands,
            "edit": edit,
        })
        .to_string()
    }

    // -- Acting ------------------------------------------------------------

    /// What `acceptNextWord` (or `acceptNextLine`) does: `{kind:
    /// 'nothing' | 'all' | 'partial', replace, text, end, until, of}`.
    #[wasm_bindgen(js_name = acceptNext)]
    pub fn accept_next(&self, editor: &FerroeditEditor, line: bool) -> JsValue {
        use core::AcceptNext;
        let Some(ghost) = &self.ghost else { return json_to_js(&json!({ "kind": "nothing" })) };
        let snippet = ghost.item.and_then(|id| self.session.item(id)).is_some_and(|i| i.snippet.is_some());
        let first: Vec<u16> = ghost.parts.first().map_or("", |p| &p.text).encode_utf16().collect();
        let word = (!line).then(|| ferroedit_core::first_default_word(&first)).flatten();
        let next = core::Session::accept_next(&EditorDoc(editor), cursor(&cursors(editor)), ghost, line, word);
        let next = match next {
            AcceptNext::Partial { .. } if snippet => AcceptNext::All,
            next => next,
        };
        json_to_js(&match next {
            AcceptNext::Nothing => json!({ "kind": "nothing" }),
            AcceptNext::All => json!({ "kind": "all" }),
            AcceptNext::Partial { replace, text, end, until, of } => json!({
                "kind": "partial",
                "replace": {
                    "startLineNumber": replace.0, "startColumn": replace.1,
                    "endLineNumber": replace.2, "endColumn": replace.3,
                },
                "text": text,
                "end": { "lineNumber": end.0, "column": end.1 },
                "until": until,
                "of": of,
            }),
        })
    }

    #[wasm_bindgen(js_name = acceptedPart)]
    pub fn accepted_part(&mut self, id: u32, until: u32, of: u32) {
        self.session.accepted_part(id, until as usize, of as usize);
    }

    #[wasm_bindgen(js_name = tabAccepts)]
    pub fn tab_accepts(&self, editor: &FerroeditEditor, tab_size: u32) -> bool {
        self.ghost.as_ref().is_some_and(|g| g.tab_accepts(&EditorDoc(editor), i64::from(tab_size)))
    }

    #[wasm_bindgen(js_name = applyChange)]
    pub fn apply_change(&mut self, range: JsValue, inserted: &str) {
        if range.is_object() {
            self.session.apply_change(span(&range), inserted);
        }
    }

    pub fn jumped(&self, id: u32) -> bool {
        self.session.jumped(id)
    }

    /// Marks the jump and answers where it goes.
    pub fn jump(&mut self, id: u32) -> JsValue {
        self.session.jump(id);
        match self.session.jump_target(id) {
            Some((line, column)) => json_to_js(&json!({ "lineNumber": line, "column": column })),
            None => JsValue::NULL,
        }
    }

    pub fn stop(&mut self) {
        self.session.stop();
        self.ghost = None;
        self.plan = None;
    }

    pub fn detach(&mut self) {
        self.session.detach();
        self.ghost = None;
        self.plan = None;
    }

    pub fn finish(&mut self) {
        self.session.finish();
        self.plan = None;
    }
}

impl InlineSession {
    fn edit_sync(&self, editor: &FerroeditEditor, geometry: &JsValue, caret: &Function) -> Option<Value> {
        let item = self.session.edit_item.and_then(|id| self.session.item(id))?;
        let plan = self.plan.as_ref()?;
        let root = (float(geometry, "rootLeft"), float(geometry, "rootTop"));
        let line_height = float(geometry, "lineHeight");
        let content_left = float(geometry, "contentLeft");
        let language = text(geometry, "languageId").unwrap_or_default();
        let edit = &item.edit;
        let target = item.hint.as_ref().and_then(|h| h.start_line).unwrap_or(edit.start_line);
        let top = caret_box(caret, target, 1).map_or(0.0, |b| b.1 - root.1);
        let far = (cursor(&cursors(editor)).0 - target).abs() > 1;
        let modified: Vec<Value> = plan["modifiedLines"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|line| {
                let line = line.as_str().unwrap_or_default();
                let spans: Vec<Value> =
                    core::syntax_spans(&|l| line_tokens(l, &language), line, 0, line.encode_utf16().count() as i64)
                        .into_iter()
                        .map(|s| json!({ "text": s.text, "className": s.class }))
                        .collect();
                json!({ "text": line, "spans": spans })
            })
            .collect();
        let grown: Vec<Value> = plan["grown"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|g| {
                let at = caret_box(
                    caret,
                    g["startLineNumber"].as_i64().unwrap_or(1),
                    g["startColumn"].as_i64().unwrap_or(1),
                );
                json!({
                    "text": g["text"],
                    "left": at.map_or(0.0, |b| b.0 - root.0),
                    "top": at.map_or(0.0, |b| b.1 - root.1),
                })
            })
            .collect();
        let visible_ranges = Array::from(&property(geometry, "visibleRanges"));
        let on_screen = visible_ranges.iter().any(|range| {
            target >= number(&range, "startLineNumber") && target <= number(&range, "endLineNumber")
        });
        let tab_action = if item.jump_to.is_some() {
            json!("jump")
        } else if item.hint_only {
            json!("inactive")
        } else {
            plan["tabAction"].clone()
        };
        Some(json!({
            "kind": plan["kind"],
            "tabAction": tab_action,
            "gutterLine": target,
            "gutterTop": top,
            "gutterWidth": content_left,
            "lineHeight": line_height,
            "contentLeft": content_left - float(geometry, "scrollLeft"),
            "top": top,
            "modifiedLines": modified,
            "grown": grown,
            "hintContent": item.hint.as_ref().map_or("", |h| h.content.as_str()),
            "hintStyle": item.hint.as_ref().map_or(0, |h| h.style),
            "menuOpen": self.session.menu_open,
            "displayName": item.display_name,
            "showCollapsed": self.options.edits_show_collapsed,
            "longDistance": far && self.options.edits_show_long_distance_hint && !item.hint_only && !on_screen,
            "filename": text(geometry, "filename").unwrap_or_default(),
            "jumpLeft": caret_box(caret, edit.start_line, edit.start_column).map_or(0.0, |b| b.0 - root.0),
        }))
    }
}

/// Where the cursor goes after `{range, text}` is inserted.
#[wasm_bindgen(js_name = inlineEndOfEdit)]
pub fn end_of_edit(edit: JsValue) -> JsValue {
    let (line, column) = core::edit_end(&text_edit(&edit));
    json_to_js(&json!({ "lineNumber": line, "column": column }))
}

fn float(value: &JsValue, key: &str) -> f64 {
    property(value, key).as_f64().unwrap_or(0.0)
}

/// `(left, top)` of the caret at a position, in viewport pixels.
fn caret_box(caret: &Function, line: i64, column: i64) -> Option<(f64, f64)> {
    let found = caret
        .call2(&JsValue::NULL, &JsValue::from_f64(line as f64), &JsValue::from_f64(column as f64))
        .ok()?;
    found.is_object().then(|| (float(&found, "left"), float(&found, "top")))
}

fn key(version: f64, line: f64, column: f64, explicit: bool, selected: &str) -> FetchKey {
    FetchKey {
        version: version as i64,
        line: line as i64,
        column: column as i64,
        explicit,
        selected: selected.to_string(),
    }
}
