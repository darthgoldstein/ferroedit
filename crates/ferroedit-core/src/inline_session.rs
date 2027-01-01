//! The state and rules of one editor's inline completions
//! (`inlineCompletionsModel.js`, `inlineCompletionsSource.js` and the
//! parts of `InlineEditsView` that decide what is drawn).
//!
//! The shell calls the providers, keeps their lists and item objects,
//! runs the timers, applies edits and fires the callbacks. It refers to
//! an item by the number the session gave it. Columns are 1-based
//! UTF-16 columns.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::model::is_js_whitespace;
use crate::inline_completions::{
    accept_next_line_index, accept_next_word_index, compute_ghost_text, edit_augments,
    ghost_telemetry_view_data, ghost_text_view_data, indentation_info, inline_edit_plan, is_visible,
    remove_common_prefix, secondary_edit_applies, split_lines, GhostTextPart, InlineSuggestOptions, TextEdit,
};

/// A range as `(start line, start column, end line, end column)`.
pub type Span = (i64, i64, i64, i64);

/// A position as `(line, column)`.
pub type Spot = (i64, i64);

/// The text the session reads.
pub trait Doc {
    fn line_content(&self, line: i64) -> String;
    /// The text in a range, with `\n` between lines.
    fn value_in_range(&self, range: Span) -> String;
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn length(text: &str) -> i64 {
    text.encode_utf16().count() as i64
}

fn is_blank(unit: u16) -> bool {
    unit == b' ' as u16 || unit == b'\t' as u16
}

fn max_column(doc: &dyn Doc, line: i64) -> i64 {
    length(&doc.line_content(line)) + 1
}

/// `getLineIndentColumn`.
fn indent_column(doc: &dyn Doc, line: i64) -> i64 {
    units(&doc.line_content(line)).iter().take_while(|&&u| is_blank(u)).count() as i64 + 1
}

/// `getLineLastNonWhitespaceColumn`: 0 on a blank line.
fn last_non_blank_column(doc: &dyn Doc, line: i64) -> i64 {
    units(&doc.line_content(line)).iter().rposition(|&u| !is_blank(u)).map_or(0, |i| i as i64 + 2)
}

/// The text of `column..column + count` of a line, as `substring` takes it.
fn substring(text: &str, from: i64, to: i64) -> String {
    let all = units(text);
    let clamp = |i: i64| (i.max(0) as usize).min(all.len());
    let (a, b) = (clamp(from), clamp(to));
    String::from_utf16_lossy(&all[a.min(b)..a.max(b)])
}

pub fn span_of(edit: &TextEdit) -> Span {
    (edit.start_line, edit.start_column, edit.end_line, edit.end_column)
}

fn contains(range: Span, (line, column): Spot) -> bool {
    (line, column) >= (range.0, range.1) && (line, column) <= (range.2, range.3)
}

pub fn edit_json(edit: &TextEdit) -> Value {
    json!({
        "startLineNumber": edit.start_line, "startColumn": edit.start_column,
        "endLineNumber": edit.end_line, "endColumn": edit.end_column, "text": edit.text,
    })
}

fn range_json(range: Span) -> Value {
    json!({
        "startLineNumber": range.0, "startColumn": range.1,
        "endLineNumber": range.2, "endColumn": range.3,
    })
}

// -- Drawing -------------------------------------------------------------

/// The tokens of one line in its language, as `(text, class)`.
pub type Tokens<'a> = dyn Fn(&str) -> Vec<(String, String)> + 'a;

/// A run of one token's class in a piece of proposed text.
#[derive(Clone, Debug, PartialEq)]
pub struct TokenSpan {
    pub text: String,
    pub class: String,
    pub first: bool,
    pub last: bool,
}

/// The token spans of `proposed` covering `count` units from `from`.
pub fn syntax_spans(tokens: &Tokens, proposed: &str, from: i64, count: i64) -> Vec<TokenSpan> {
    let mut out = Vec::new();
    let mut offset = 0i64;
    for (text, class) in tokens(proposed) {
        let start = offset;
        offset += length(&text);
        let (a, b) = (start.max(from), offset.min(from + count));
        if b > a {
            out.push(TokenSpan { text: substring(&text, a - start, b - start), class, first: false, last: false });
        }
    }
    if out.is_empty() {
        let text = substring(proposed, from, from + count);
        return vec![TokenSpan { text, class: "mtk1".to_string(), first: true, last: true }];
    }
    if let Some(span) = out.first_mut() {
        span.first = true;
    }
    if let Some(span) = out.last_mut() {
        span.last = true;
    }
    out
}

/// `line` with `text` inserted at `column`.
fn inserted(line: &str, column: i64, text: &str) -> String {
    substring(line, 0, column - 1) + text + &substring(line, column - 1, i64::MAX)
}

fn decoration(range: Span, options: Value) -> Value {
    json!({ "range": range_json(range), "options": options })
}

/// Text drawn at a position without being in the model.
fn injected(line: i64, column: i64, description: &str, side: &str, content: &str, class: &str) -> Value {
    let mut options = json!({ "description": description, "showIfCollapsed": true });
    // `cursorStops: 0` is `InjectedTextCursorStops.Left`.
    options[side] = json!({ "content": content, "inlineClassName": class, "cursorStops": 0 });
    decoration((line, column, line, column), options)
}

/// How ghost text is drawn.
#[derive(Clone, Debug, Default)]
pub struct GhostView {
    pub decorations: Vec<Value>,
    /// `{content, decorations}` of the lines below the ghost line.
    pub additional_lines: Vec<Value>,
    pub class: String,
    pub telemetry: Value,
}

/// `GhostTextView`: the decorations of ghost text. `cursor_column` is the
/// start column of the first selection.
pub fn ghost_view(
    doc: &dyn Doc,
    ghost: &Ghost,
    options: &InlineSuggestOptions,
    warning: bool,
    cursor_column: i64,
    tokens: &Tokens,
) -> GhostView {
    let line_content = doc.line_content(ghost.line);
    let (inline_texts, additional, hidden) = ghost_text_view_data(&ghost.parts, &line_content);
    let telemetry = ghost_telemetry_view_data(&ghost.parts, &line_content, cursor_column);
    let visible_count: i64 = ghost
        .parts
        .iter()
        .flat_map(|p| p.text.encode_utf16())
        .filter(|&u| !is_js_whitespace(u))
        .count() as i64;
    let mut class = String::new();
    if warning {
        class.push_str(" warning");
    }
    if visible_count > 0 && visible_count < 3 {
        class.push_str(" short-text");
    } else if options.syntax_highlighting_enabled {
        class.push_str(" syntax-highlighted");
    }
    let mut decorations = Vec::new();
    if let Some((from, to)) = hidden {
        decorations.push(decoration(
            (ghost.line, from, ghost.line, to),
            json!({ "inlineClassName": "ghost-text-hidden", "description": "ghost-text-hidden" }),
        ));
    }
    let highlighted = options.syntax_highlighting_enabled && !class.contains("warning");
    let mut push = |line: i64, column: i64, text: &str, preview: bool| {
        let mut extra = class.clone();
        if length(text) < 5 {
            extra.push_str(" short-text");
        }
        let prefix = if preview { "ghost-text-decoration-preview" } else { "ghost-text-decoration" };
        let base = format!("{prefix}{extra}");
        // One span for each token of the proposed line, with its class.
        if highlighted {
            let proposed = inserted(&doc.line_content(line), column, text);
            for span in syntax_spans(tokens, &proposed, column - 1, length(text)) {
                let class = format!("{} {base}", span.class);
                decorations.push(injected(line, column, "ghost-text-decoration", "after", &span.text, &class));
            }
        } else {
            decorations.push(injected(line, column, "ghost-text-decoration", "after", text, &base));
        }
    };
    for (column, text, preview) in &inline_texts {
        if !text.is_empty() {
            push(ghost.line, *column, text, *preview);
        }
    }
    for secondary in &ghost.secondary {
        for part in &secondary.parts {
            let first = part.text.split('\n').next().unwrap_or_default();
            if !first.is_empty() {
                push(secondary.line, part.column, first, false);
            }
        }
    }
    GhostView {
        decorations,
        additional_lines: additional
            .iter()
            .map(|(content, marks)| json!({ "content": content, "decorations": marks }))
            .collect(),
        class,
        telemetry,
    }
}

/// `InlineEditsView`: the decorations of a planned inline edit.
pub fn edit_decorations(doc: &dyn Doc, item: &Item, plan: &Value, tokens: &Tokens) -> Vec<Value> {
    let mut out = Vec::new();
    let edit = &item.edit;
    let kind = plan["kind"].as_str().unwrap_or_default();
    if kind == "jumpTo" {
        out.push(decoration(
            (edit.start_line, edit.start_column, edit.start_line, edit.start_column),
            json!({
                "description": "inline-edit-jump-to-decoration",
                "inlineClassNameAffectsLetterSpacing": true,
                "before": { "content": "          ", "inlineClassName": "inline-edit-jump-to-decoration" },
                "showIfCollapsed": true,
            }),
        ));
        return out;
    }
    if item.hint_only {
        return out;
    }
    let inner = plan["inner"].as_array().map(Vec::as_slice).unwrap_or_default();
    let words = kind == "wordReplacements" || kind == "collapsed";
    let insertion = kind == "insertionInline";
    for change in inner {
        let number = |key: &str| change["originalRange"][key].as_i64().unwrap_or(1);
        let range = (number("startLineNumber"), number("startColumn"), number("endLineNumber"), number("endColumn"));
        let single = range.0 == range.2;
        let original = change["original"].as_str().unwrap_or_default();
        let modified = change["modified"].as_str().unwrap_or_default();
        if !original.is_empty() && !words {
            let single_line = if insertion && single { " single-line-inline" } else { "" };
            out.push(decoration(
                range,
                json!({
                    "description": "char-delete",
                    "inlineClassName": format!("inlineCompletions-char-delete{single_line}"),
                    "showIfCollapsed": true,
                }),
            ));
        }
        if original.is_empty() && !modified.is_empty() && insertion {
            out.push(decoration(
                range,
                json!({
                    "description": "char-delete",
                    "after": {
                        "content": "",
                        "inlineClassName": "inlineCompletions-char-delete empty single-line-inline",
                        "cursorStops": 0,
                    },
                    "showIfCollapsed": true,
                }),
            ));
        }
        if !modified.is_empty() && !insertion && !words {
            out.push(injected(range.2, range.3, "char-insert", "after", "", "inlineCompletions-char-insert"));
        }
        if !modified.is_empty() && insertion {
            // Syntax-tokenized inserted text, as the diff view does.
            let proposed = inserted(&doc.line_content(range.0), range.1, modified);
            for span in syntax_spans(tokens, &proposed, range.1 - 1, length(modified)) {
                let class = format!(
                    "{} inlineCompletions-char-insert single-line-inline{}{}",
                    span.class,
                    if span.first { " start" } else { "" },
                    if span.last { " end" } else { "" },
                );
                out.push(injected(range.0, range.1, "inserted-text", "after", &span.text, &class));
            }
        }
    }
    if kind == "deletion" && inner.is_empty() {
        out.push(decoration(
            span_of(edit),
            json!({
                "description": "char-delete",
                "inlineClassName": "inlineCompletions-char-delete",
                "showIfCollapsed": true,
            }),
        ));
    }
    out
}

// -- Providers -----------------------------------------------------------

/// A provider's group and the groups it shuts out.
#[derive(Clone, Debug, Default)]
pub struct ProviderGroup {
    pub group_id: Option<String>,
    pub excludes: Vec<String>,
}

/// `getAvailableProviders`: the providers that neither the option
/// `experimental.suppressInlineSuggestions` nor another provider shuts out.
pub fn available_providers(providers: &[ProviderGroup], suppressed: &str) -> Vec<usize> {
    let off: Vec<&str> = suppressed.split(',').collect();
    let shown = |p: &ProviderGroup, list: &[&str]| match &p.group_id {
        Some(id) if !id.is_empty() => !list.contains(&id.as_str()),
        _ => true,
    };
    let first: Vec<usize> = (0..providers.len()).filter(|&i| shown(&providers[i], &off)).collect();
    let excluded: Vec<&str> =
        first.iter().flat_map(|&i| providers[i].excludes.iter().map(String::as_str)).collect();
    first.into_iter().filter(|&i| shown(&providers[i], &excluded)).collect()
}

/// What a fetch asks about. Two equal requests get one answer
/// (`UpdateRequest.satisfies`).
#[derive(Clone, Debug, PartialEq)]
pub struct FetchKey {
    pub version: i64,
    pub line: i64,
    pub column: i64,
    pub explicit: bool,
    /// The suggest widget's focused item, or nothing.
    pub selected: String,
}

impl FetchKey {
    fn answers(&self, next: &FetchKey) -> bool {
        self.version == next.version
            && self.line == next.line
            && self.column == next.column
            && self.selected == next.selected
            && (!next.explicit || self.explicit)
    }
}

// -- Items ---------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hint {
    pub start_line: Option<i64>,
    pub content: String,
    pub style: i64,
}

/// One provider item, normalised (`InlineSuggestionItem`).
#[derive(Clone, Debug)]
pub struct Item {
    pub edit: TextEdit,
    pub jump_to: Option<Spot>,
    pub hint_only: bool,
    pub cross_file: bool,
    pub is_inline_edit: bool,
    pub show_inline_edit_menu: bool,
    pub show_range: Option<Span>,
    /// A snippet with placeholders, which is accepted as a whole.
    pub snippet: Option<String>,
    pub hint: Option<Hint>,
    pub warning: Option<String>,
    pub display_name: String,
    /// Whether it showed at the cursor of its request.
    pub visible_at_fetch: bool,
    pub partial_count: u32,
    pub partial_characters: u32,
    pub partial_ratio: f64,
}

impl Item {
    pub fn new(edit: TextEdit) -> Item {
        Item {
            edit,
            jump_to: None,
            hint_only: false,
            cross_file: false,
            is_inline_edit: false,
            show_inline_edit_menu: false,
            show_range: None,
            snippet: None,
            hint: None,
            warning: None,
            display_name: String::new(),
            visible_at_fetch: false,
            partial_count: 0,
            partial_characters: 0,
            partial_ratio: 0.0,
        }
    }

    /// The semantic id: two items with one id are the same suggestion.
    pub fn id(&self) -> String {
        let e = &self.edit;
        format!("{},{}-{},{}:{}", e.start_line, e.start_column, e.end_line, e.end_column, e.text)
    }

    /// `InlineSuggestionItem.create`: an item is an inline edit when it
    /// says so, jumps, is only a hint, or targets another file.
    pub fn is_edit(&self) -> bool {
        self.is_inline_edit || self.jump_to.is_some() || self.hint_only || self.cross_file
    }
}

/// The suggest widget's focused item as a text edit.
#[derive(Clone, Debug)]
pub struct Suggested {
    pub edit: TextEdit,
    pub preview: bool,
    pub preview_mode: String,
}

/// The ghost text at one more cursor.
#[derive(Clone, Debug)]
pub struct Secondary {
    pub line: i64,
    pub parts: Vec<GhostTextPart>,
    pub edit: TextEdit,
}

#[derive(Clone, Debug)]
pub struct Ghost {
    pub line: i64,
    pub parts: Vec<GhostTextPart>,
    pub edit: TextEdit,
    pub item: Option<u32>,
    /// The suggest widget's item, when the ghost text previews or extends it.
    pub suggest_edit: Option<TextEdit>,
    pub secondary: Vec<Secondary>,
}

impl Ghost {
    pub fn edits(&self) -> Vec<&TextEdit> {
        std::iter::once(&self.edit).chain(self.secondary.iter().map(|s| &s.edit)).collect()
    }

    /// Tab accepts the ghost text, unless a suggest item is selected and
    /// the indentation to accept is a whole tab stop or more.
    pub fn tab_accepts(&self, doc: &dyn Doc, tab_size: i64) -> bool {
        if self.suggest_edit.is_none() {
            return true;
        }
        let first = self.parts.first();
        let first_line = first.and_then(|p| p.text.split('\n').next()).unwrap_or_default();
        let (_, less) = indentation_info(
            first.map_or(1, |p| p.column),
            first_line,
            indent_column(doc, self.line),
            tab_size.max(1),
        );
        less
    }

    pub fn json(&self) -> Value {
        let parts = |p: &[GhostTextPart]| p.iter().map(GhostTextPart::to_json).collect::<Vec<_>>();
        json!({
            "line": self.line,
            "parts": parts(&self.parts),
            "edit": edit_json(&self.edit),
            "item": self.item,
            "fromSuggest": self.suggest_edit.is_some(),
            "suggestEdit": self.suggest_edit.as_ref().map(edit_json),
            "edits": self.edits().into_iter().map(edit_json).collect::<Vec<_>>(),
            "secondary": self.secondary.iter().map(|s| json!({
                "line": s.line, "parts": parts(&s.parts), "edit": edit_json(&s.edit),
            })).collect::<Vec<_>>(),
        })
    }
}

/// One list of a fetch: its items and its `suppressSuggestions`.
#[derive(Clone, Debug, Default)]
pub struct Fetched {
    pub items: Vec<u32>,
    pub suppress_suggestions: Option<bool>,
}

/// Which lists of a fetch stay.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Taken {
    pub lists: Vec<usize>,
    /// The others with why they are disposed: `empty` or `notTaken`.
    /// A list of items for other files only is not disposed.
    pub dropped: Vec<(usize, &'static str)>,
}

/// What a partial accept does.
#[derive(Clone, Debug, PartialEq)]
pub enum AcceptNext {
    Nothing,
    All,
    Partial {
        replace: Span,
        text: String,
        end: Spot,
        /// How much of the ghost text is taken.
        until: usize,
        of: usize,
    },
}

/// `executeEdits` leaves the cursor after the inserted text.
pub fn edit_end(edit: &TextEdit) -> Spot {
    let lines = split_lines(&edit.text);
    if lines.len() <= 1 {
        (edit.start_line, edit.start_column + length(&edit.text))
    } else {
        (edit.start_line + lines.len() as i64 - 1, length(lines.last().map_or("", String::as_str)) + 1)
    }
}

/// A selection as `(anchor, cursor)`.
pub type Cursors = (Spot, Spot);

fn ordered((a, b): Cursors) -> Span {
    let (from, to) = if a <= b { (a, b) } else { (b, a) };
    (from.0, from.1, to.0, to.1)
}

/// Whether Tab would indent at one of the selections, so that it must
/// not jump to or accept an inline edit.
pub fn tab_should_indent(doc: &dyn Doc, selections: &[Cursors]) -> bool {
    selections.iter().any(|&selection| {
        let (start_line, start_column, end_line, end_column) = ordered(selection);
        if selection.0 == selection.1 {
            return doc.line_content(start_line).is_empty();
        }
        if start_line != end_line {
            return true;
        }
        let indent = indent_column(doc, start_line);
        let end = last_non_blank_column(doc, start_line).max(indent);
        start_column <= indent && end_column >= end
    })
}

// -- The session ---------------------------------------------------------

#[derive(Debug, Default)]
pub struct Session {
    store: HashMap<u32, Item>,
    next: u32,
    /// The items of the last fetch, in provider order.
    items: Vec<u32>,
    index: usize,
    selected: Option<String>,
    pub active: bool,
    seq: u32,
    last_fetch: Option<FetchKey>,
    /// 0 automatic, 1 explicit.
    pub last_trigger_kind: Option<u8>,
    pub suppress_suggestions: bool,
    pub edit_item: Option<u32>,
    /// The id of the item that a jump went to; a later item with it counts too.
    jumped_to: Option<String>,
    pub in_accept_flow: bool,
    pub menu_open: bool,
    /// An edit of an accept is being applied.
    pub accepting: bool,
    pub accepting_partially: bool,
    /// Quick suggestions wait while ghost text shows.
    pub quick_waiting: bool,
    /// The line of the ghost text and the leftmost column it had there:
    /// the toolbar does not move with the cursor.
    anchor: Option<Spot>,
    suggest_key: Option<String>,
}

impl Session {
    pub fn item(&self, id: u32) -> Option<&Item> {
        self.store.get(&id)
    }

    pub fn item_mut(&mut self, id: u32) -> Option<&mut Item> {
        self.store.get_mut(&id)
    }

    /// Keeps an item of a new list, noting whether it shows at `cursor`.
    pub fn add_item(&mut self, doc: &dyn Doc, cursor: Spot, item: Item) -> u32 {
        self.next += 1;
        self.store.insert(self.next, item);
        let visible = self.visible(doc, cursor, self.next);
        if let Some(item) = self.store.get_mut(&self.next) {
            item.visible_at_fetch = visible;
        }
        self.next
    }

    /// The shell disposed the lists these items were in.
    pub fn release(&mut self, ids: &[u32]) {
        for id in ids {
            self.store.remove(id);
        }
        self.items.retain(|id| !ids.contains(id));
    }

    pub fn clear_items(&mut self) {
        self.items.clear();
        self.suppress_suggestions = false;
    }

    // -- Fetching --------------------------------------------------------

    /// Whether the last answer serves this request too.
    pub fn answered(&self, key: &FetchKey) -> bool {
        self.last_fetch.as_ref().is_some_and(|last| last.answers(key))
    }

    /// A new request: the number that `is_current` takes.
    pub fn begin_fetch(&mut self) -> u32 {
        self.seq += 1;
        self.seq
    }

    pub fn is_current(&self, seq: u32) -> bool {
        seq == self.seq
    }

    pub fn forget_fetch(&mut self) {
        self.last_fetch = None;
    }

    /// `InlineCompletionsSource` asks again when the suggest widget's
    /// item changes.
    pub fn suggest_changed(&mut self, edit: &TextEdit, version: i64) -> bool {
        let key = format!("{}:{}:{version}", edit.start_column, edit.text);
        if self.suggest_key.as_deref() == Some(&key) {
            return false;
        }
        self.suggest_key = Some(key);
        true
    }

    /// `createStateWithAppliedResults`: with a visible completion the
    /// inline edits are dropped, and otherwise the completions; of items
    /// with one id the first stays.
    pub fn take(
        &mut self,
        doc: &dyn Doc,
        cursor: Spot,
        key: FetchKey,
        lists: &[Fetched],
        include_edits: bool,
        include_completions: bool,
    ) -> Taken {
        let explicit = key.explicit;
        self.last_fetch = Some(key);
        let eligible: Vec<u32> = lists
            .iter()
            .flat_map(|l| l.items.iter().copied())
            .filter(|id| {
                let Some(item) = self.store.get(id) else { return false };
                // Standalone Monaco cannot resolve the model of another file.
                if item.cross_file {
                    return false;
                }
                let edit = item.is_edit() || item.show_inline_edit_menu;
                if edit {
                    include_edits
                } else {
                    include_completions
                }
            })
            .collect();
        let prefer_completion = eligible
            .iter()
            .any(|id| !self.store[id].is_edit() && self.store[id].visible_at_fetch);
        let mut seen: Vec<String> = Vec::new();
        let taken: Vec<u32> = eligible
            .into_iter()
            .filter(|id| {
                let item = &self.store[id];
                if prefer_completion == item.is_edit() {
                    return false;
                }
                let key = item.id();
                if seen.contains(&key) {
                    return false;
                }
                seen.push(key);
                true
            })
            .collect();
        let mut out = Taken::default();
        for (index, list) in lists.iter().enumerate() {
            if list.items.iter().any(|id| taken.contains(id)) {
                out.lists.push(index);
            } else if !list.items.is_empty()
                && list.items.iter().all(|id| self.store.get(id).is_some_and(|i| i.cross_file))
            {
                continue;
            } else {
                out.dropped.push((index, if list.items.is_empty() { "empty" } else { "notTaken" }));
            }
        }
        self.items = taken;
        self.last_trigger_kind = Some(u8::from(explicit));
        self.suppress_suggestions =
            out.lists.iter().find_map(|&i| lists[i].suppress_suggestions).unwrap_or(false);
        let visible = self.visible_items(doc, cursor);
        let kept = visible.iter().position(|&id| Some(self.store[&id].id()) == self.selected);
        self.index = kept.unwrap_or(0);
        if let Some(&id) = visible.get(self.index) {
            self.selected = Some(self.store[&id].id());
        }
        out
    }

    // -- What shows ------------------------------------------------------

    /// `InlineSuggestionItem.isVisible`, for completions.
    pub fn visible(&self, doc: &dyn Doc, cursor: Spot, id: u32) -> bool {
        let Some(item) = self.store.get(&id) else { return false };
        if item.is_edit() || item.show_range.is_some_and(|range| !contains(range, cursor)) {
            return false;
        }
        is_visible(
            &item.edit,
            &doc.value_in_range(span_of(&item.edit)),
            cursor.0,
            cursor.1,
            indent_column(doc, item.edit.start_line),
        )
    }

    pub fn visible_items(&self, doc: &dyn Doc, cursor: Spot) -> Vec<u32> {
        self.items.iter().copied().filter(|&id| self.visible(doc, cursor, id)).collect()
    }

    /// `next` and `previous`.
    pub fn step(&mut self, doc: &dyn Doc, cursor: Spot, delta: i64) -> bool {
        let visible = self.visible_items(doc, cursor);
        if visible.is_empty() {
            return false;
        }
        let count = visible.len() as i64;
        self.index = (self.index as i64 + delta).rem_euclid(count) as usize;
        self.selected = Some(self.store[&visible[self.index]].id());
        true
    }

    /// `2/3` in the toolbar of an explicit request.
    pub fn count_label(&self, visible: usize) -> String {
        if self.last_trigger_kind == Some(1) && visible > 0 {
            format!("{}/{visible}", self.index.min(visible - 1) + 1)
        } else {
            String::new()
        }
    }

    fn parts_for(
        doc: &dyn Doc,
        cursor: Spot,
        edit: &TextEdit,
        mode: &str,
        preview_suffix: usize,
    ) -> Option<Vec<GhostTextPart>> {
        let mut clamped = edit.clone();
        clamped.end_column = clamped.end_column.min(max_column(doc, edit.end_line));
        compute_ghost_text(
            &clamped,
            &doc.line_content(edit.start_line),
            &doc.value_in_range(span_of(&clamped)),
            mode,
            if cursor.0 == edit.start_line { cursor.1 } else { 0 },
            preview_suffix,
        )
    }

    /// The ghost text (`_computeAugmentation` and `getSecondaryEdits`).
    pub fn ghost(
        &self,
        doc: &dyn Doc,
        selections: &[Cursors],
        options: &InlineSuggestOptions,
        suggested: Option<&Suggested>,
    ) -> Option<Ghost> {
        let cursor = selections.first()?.1;
        if let Some(suggest) = suggested.filter(|_| options.experimental_show_on_suggest_conflict == "never") {
            let typed = remove_common_prefix(&suggest.edit, &doc.value_in_range(span_of(&suggest.edit)), None);
            let augmented = self.items.iter().find_map(|&id| {
                let item = &self.store[&id];
                if item.is_edit() {
                    return None;
                }
                let valid = (item.edit.start_line, item.edit.start_column, suggest.edit.end_line, suggest.edit.end_column);
                let edit =
                    remove_common_prefix(&item.edit, &doc.value_in_range(span_of(&item.edit)), Some(valid));
                edit_augments(&edit, &typed).then_some((id, edit))
            });
            if augmented.is_none() && !suggest.preview {
                return None;
            }
            let item = augmented.as_ref().map(|a| a.0);
            let edit = augmented.map_or_else(|| typed.clone(), |a| a.1);
            let suffix = if item.is_some() { (length(&edit.text) - length(&typed.text)).max(0) as usize } else { 0 };
            let parts = Self::parts_for(doc, cursor, &edit, &suggest.preview_mode, suffix)?;
            return Some(Ghost {
                line: edit.start_line,
                parts,
                edit,
                item,
                suggest_edit: Some(typed),
                secondary: Vec::new(),
            });
        }
        if !self.active {
            return None;
        }
        let visible = self.visible_items(doc, cursor);
        let id = *visible.get(self.index.min(visible.len().checked_sub(1)?))?;
        let item = &self.store[&id];
        let parts = Self::parts_for(doc, cursor, &item.edit, &options.mode, 0)?;
        if parts.iter().all(|p| p.text.is_empty()) {
            return None;
        }
        Some(Ghost {
            line: item.edit.start_line,
            parts,
            edit: item.edit.clone(),
            item: Some(id),
            suggest_edit: None,
            secondary: Self::secondary(doc, selections, &item.edit, &options.mode),
        })
    }

    /// The same edit at each other cursor whose surroundings match the
    /// first one's.
    fn secondary(doc: &dyn Doc, selections: &[Cursors], edit: &TextEdit, mode: &str) -> Vec<Secondary> {
        let mut out = Vec::new();
        if selections.len() < 2 || edit.start_line != edit.end_line {
            return out;
        }
        let primary = selections[0].1;
        let from = edit.start_column.min(primary.1);
        let to = edit.end_column.max(primary.1);
        let context = doc.value_in_range((primary.0, from, primary.0, to));
        for &(_, cursor) in &selections[1..] {
            let start_column = cursor.1 + (edit.start_column - primary.1);
            let end_column = cursor.1 + (edit.end_column - primary.1);
            if start_column < 1 {
                continue;
            }
            let here = doc.value_in_range((
                cursor.0,
                cursor.1 + (from - primary.1),
                cursor.0,
                cursor.1 + (to - primary.1),
            ));
            if !secondary_edit_applies(&context, &here) {
                continue;
            }
            let moved = TextEdit {
                start_line: cursor.0,
                start_column,
                end_line: cursor.0,
                end_column,
                text: edit.text.clone(),
            };
            let parts = compute_ghost_text(
                &moved,
                &doc.line_content(cursor.0),
                &doc.value_in_range(span_of(&moved)),
                mode,
                cursor.1,
                0,
            );
            if let Some(parts) = parts.filter(|parts| parts.iter().any(|p| !p.text.is_empty())) {
                out.push(Secondary { line: cursor.0, parts, edit: moved });
            }
        }
        out
    }

    /// The shown inline edit: the last edit item, unless a completion is
    /// visible.
    pub fn shown_edit(&self, doc: &dyn Doc, cursor: Spot, ghost: Option<&Ghost>) -> Option<u32> {
        if !self.active || ghost.is_some_and(|g| g.item.is_some()) {
            return None;
        }
        let edit = self.items.iter().rev().copied().find(|id| self.store[id].is_edit())?;
        self.visible_items(doc, cursor).is_empty().then_some(edit)
    }

    /// The column the toolbar stands at, on the ghost text's line.
    pub fn anchor_column(&mut self, ghost: &Ghost) -> i64 {
        let first = ghost.parts.first().map_or(1, |p| p.column);
        let column = match self.anchor {
            Some((line, column)) if line == ghost.line => column.min(first),
            _ => first,
        };
        self.anchor = Some((ghost.line, column));
        column
    }

    pub fn forget_anchor(&mut self) {
        self.anchor = None;
    }

    // -- Inline edits ----------------------------------------------------

    pub fn jumped(&self, id: u32) -> bool {
        self.store.get(&id).is_some_and(|item| self.jumped_to == Some(item.id()))
    }

    pub fn jump(&mut self, id: u32) {
        self.jumped_to = self.store.get(&id).map(Item::id);
        self.menu_open = false;
    }

    /// Where a jump goes.
    pub fn jump_target(&self, id: u32) -> Option<Spot> {
        let item = self.store.get(&id)?;
        Some(item.jump_to.unwrap_or((item.edit.start_line, item.edit.start_column)))
    }

    /// How an inline edit is drawn (`InlineEditsView`'s decision).
    pub fn edit_plan(
        &self,
        doc: &dyn Doc,
        id: u32,
        selections: &[Cursors],
        options: &InlineSuggestOptions,
        char_width: f64,
        room: f64,
    ) -> Option<Value> {
        let item = self.store.get(&id)?;
        let cursor = selections.first()?.1;
        let edit = &item.edit;
        let lines: Vec<String> = (edit.start_line..=edit.end_line).map(|l| doc.line_content(l)).collect();
        let jumped = self.jumped(id);
        let widest = lines.iter().map(|l| length(l)).max().unwrap_or(0) as f64 * char_width;
        let original = if item.jump_to.is_some() || item.hint_only {
            String::new()
        } else {
            doc.value_in_range(span_of(edit))
        };
        let mut plan = inline_edit_plan(
            edit,
            &original,
            &lines,
            cursor.0,
            cursor.1,
            item.hint.is_none() && item.jump_to.is_none() && options.edits_show_collapsed && !jumped,
            &options.edits_render_side_by_side,
            &options.edits_allow_code_shifting,
            widest * 2.0 < room,
            self.in_accept_flow,
            jumped,
            tab_should_indent(doc, selections),
        );
        if item.jump_to.is_some() {
            plan["kind"] = json!("jumpTo");
        } else if item.hint_only || (item.hint.is_some() && !jumped) {
            plan["kind"] = json!("custom");
        }
        Some(plan)
    }

    // -- Accepting -------------------------------------------------------

    /// `acceptNextWord` and `acceptNextLine`.
    pub fn accept_next(
        doc: &dyn Doc,
        cursor: Spot,
        ghost: &Ghost,
        line: bool,
        word_match: Option<(usize, usize)>,
    ) -> AcceptNext {
        let Some(first) = ghost.parts.first() else { return AcceptNext::Nothing };
        if ghost.item.is_none() || ghost.parts.iter().all(|p| p.text.is_empty()) {
            return AcceptNext::Nothing;
        }
        let total = length(&first.text) as usize;
        let until = if line {
            accept_next_line_index(&first.text)
        } else {
            accept_next_word_index(&first.text, word_match)
        };
        if until == total && ghost.parts.len() == 1 {
            return AcceptNext::All;
        }
        let replace = (cursor.0, cursor.1, ghost.line, first.column);
        let (from, to) = (replace.1, replace.3);
        // The range may run backwards when the ghost text starts before the cursor.
        let range = if (replace.0, from) <= (replace.2, to) { replace } else { (replace.2, to, replace.0, from) };
        let text = doc.value_in_range(range) + &substring(&first.text, 0, until as i64);
        let end = edit_end(&TextEdit {
            start_line: cursor.0,
            start_column: cursor.1,
            end_line: cursor.0,
            end_column: cursor.1,
            text: text.clone(),
        });
        AcceptNext::Partial { replace: range, text, end, until, of: total }
    }

    /// Counts a partial accept for the provider's report.
    pub fn accepted_part(&mut self, id: u32, until: usize, of: usize) {
        let Some(item) = self.store.get_mut(&id) else { return };
        item.partial_count += 1;
        item.partial_characters += until as u32;
        let share = if of > 0 { until as f64 / of as f64 } else { 1.0 };
        item.partial_ratio = (item.partial_ratio + (1.0 - item.partial_ratio) * share).min(1.0);
    }

    // -- Changes ---------------------------------------------------------

    /// One content change applied to the items' edits (single-line).
    pub fn apply_change(&mut self, range: Span, inserted: &str) {
        let ids = self.items.clone();
        for id in ids {
            let Some(item) = self.store.get_mut(&id) else { continue };
            let edit = &mut item.edit;
            if range.0 != range.2 || edit.start_line != edit.end_line || range.0 != edit.start_line {
                continue;
            }
            let delta = length(inserted) - (range.3 - range.1);
            if range.3 <= edit.start_column {
                edit.start_column += delta;
                edit.end_column += delta;
            } else if range.1 >= edit.start_column && range.3 <= edit.end_column {
                // Typing or deleting inside the replaced range: the final
                // text is unchanged when the change matches it.
                let offset = range.1 - edit.start_column;
                if substring(&edit.text, offset, offset + length(inserted)) == inserted {
                    edit.end_column += delta;
                }
            }
        }
    }

    /// `stop`: nothing is shown or asked for any more.
    pub fn stop(&mut self) {
        self.seq += 1;
        self.active = false;
        self.last_fetch = None;
        self.items.clear();
        self.selected = None;
        self.index = 0;
        self.edit_item = None;
        self.menu_open = false;
    }

    /// The editor gets another model.
    pub fn detach(&mut self) {
        self.seq += 1;
        self.active = false;
        self.items.clear();
        self.edit_item = None;
    }

    /// An accept or a jump ended the session.
    pub fn finish(&mut self) {
        self.active = false;
        self.items.clear();
        self.edit_item = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Lines(Vec<&'static str>);

    impl Doc for Lines {
        fn line_content(&self, line: i64) -> String {
            self.0.get(line as usize - 1).copied().unwrap_or_default().to_string()
        }
        fn value_in_range(&self, (sl, sc, el, ec): Span) -> String {
            if sl == el {
                return substring(&self.line_content(sl), sc - 1, ec - 1);
            }
            let mut out = substring(&self.line_content(sl), sc - 1, i64::MAX);
            for line in sl + 1..el {
                out.push('\n');
                out.push_str(&self.line_content(line));
            }
            out.push('\n');
            out.push_str(&substring(&self.line_content(el), 0, ec - 1));
            out
        }
    }

    fn edit(line: i64, from: i64, to: i64, text: &str) -> TextEdit {
        TextEdit { start_line: line, start_column: from, end_line: line, end_column: to, text: text.to_string() }
    }

    fn key(explicit: bool) -> FetchKey {
        FetchKey { version: 1, line: 1, column: 4, explicit, selected: String::new() }
    }

    #[test]
    fn providers_shut_each_other_out() {
        let provider = |id: &str, excludes: &[&str]| ProviderGroup {
            group_id: Some(id.to_string()),
            excludes: excludes.iter().map(|s| s.to_string()).collect(),
        };
        let all = [provider("a", &["b"]), provider("b", &[]), provider("c", &[]), ProviderGroup::default()];
        assert_eq!(available_providers(&all, ""), vec![0, 2, 3]);
        assert_eq!(available_providers(&all, "a,c"), vec![1, 3]);
    }

    #[test]
    fn an_explicit_request_is_not_answered_by_an_automatic_one() {
        let mut session = Session::default();
        let doc = Lines(vec!["con"]);
        assert!(!session.answered(&key(false)));
        session.take(&doc, (1, 4), key(false), &[], true, true);
        assert!(session.answered(&key(false)));
        assert!(!session.answered(&key(true)));
        session.stop();
        assert!(!session.answered(&key(false)));
    }

    #[test]
    fn a_visible_completion_drops_the_inline_edits_and_duplicates() {
        let doc = Lines(vec!["con"]);
        let mut session = Session::default();
        let first = session.add_item(&doc, (1, 4), Item::new(edit(1, 1, 4, "console")));
        let same = session.add_item(&doc, (1, 4), Item::new(edit(1, 1, 4, "console")));
        let mut other = Item::new(edit(1, 1, 4, "const"));
        other.is_inline_edit = true;
        let other = session.add_item(&doc, (1, 4), other);
        let lists = [
            Fetched { items: vec![first], suppress_suggestions: None },
            Fetched { items: vec![same, other], suppress_suggestions: Some(true) },
            Fetched::default(),
        ];
        let taken = session.take(&doc, (1, 4), key(true), &lists, true, true);
        assert_eq!(taken, Taken { lists: vec![0], dropped: vec![(1, "notTaken"), (2, "empty")] });
        assert!(!session.suppress_suggestions);
        assert_eq!(session.visible_items(&doc, (1, 4)), vec![first]);
        assert_eq!(session.count_label(1), "1/1");
    }

    #[test]
    fn ghost_text_accepts_by_word() {
        let doc = Lines(vec!["con"]);
        let mut session = Session::default();
        session.active = true;
        let id = session.add_item(&doc, (1, 4), Item::new(edit(1, 1, 4, "console.log(x)")));
        session.take(&doc, (1, 4), key(false), &[Fetched { items: vec![id], suppress_suggestions: None }], true, true);
        let cursors = [((1, 4), (1, 4))];
        let ghost = session.ghost(&doc, &cursors, &InlineSuggestOptions::default(), None).expect("ghost text");
        assert_eq!(ghost.parts[0].text, "sole.log(x)");
        match Session::accept_next(&doc, (1, 4), &ghost, false, Some((0, 4))) {
            AcceptNext::Partial { text, end, until, of, .. } => {
                assert_eq!((text.as_str(), end, until, of), ("sole", (1, 8), 4, 11));
                session.accepted_part(id, until, of);
                assert_eq!(session.item(id).map(|i| i.partial_characters), Some(4));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn typing_the_suggestion_moves_its_range_along() {
        let doc = Lines(vec!["con"]);
        let mut session = Session::default();
        let id = session.add_item(&doc, (1, 4), Item::new(edit(1, 1, 4, "console")));
        session.take(&doc, (1, 4), key(false), &[Fetched { items: vec![id], suppress_suggestions: None }], true, true);
        session.apply_change((1, 4, 1, 4), "s");
        assert_eq!(session.item(id).map(|i| i.edit.end_column), Some(5));
        session.apply_change((1, 1, 1, 1), "  ");
        assert_eq!(session.item(id).map(|i| (i.edit.start_column, i.edit.end_column)), Some((3, 7)));
    }

    #[test]
    fn tab_indents_rather_than_jumps_on_an_empty_line_or_a_whole_line() {
        let doc = Lines(vec!["", "  ab  "]);
        assert!(tab_should_indent(&doc, &[((1, 1), (1, 1))]));
        assert!(!tab_should_indent(&doc, &[((2, 3), (2, 3))]));
        assert!(tab_should_indent(&doc, &[((2, 5), (2, 1))]));
        assert!(!tab_should_indent(&doc, &[((2, 4), (2, 5))]));
    }
}
