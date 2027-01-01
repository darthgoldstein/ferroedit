//! One editor's code action controller and action menu
//! (`codeActionModel.js`, `codeActionController.js`,
//! `codeActionCommands.js`, `lightBulbWidget.js`, `actionList.js`). The
//! providers, their action objects, the timers, decorations and the
//! edits stay with the host; actions are named here by their place in
//! the host's lists.

use serde_json::{json, Map, Value};

use crate::code_action::{
    self as ca, command_args, keybinding_label, menu_items, supported_contains, ActionMeta,
    HierarchicalKind, MenuAction, TRIGGER_AUTO, TRIGGER_INVOKE,
};

const ROW_HEIGHT: f64 = 24.0;

fn contains(parent: &str, child: Option<&str>) -> bool {
    child.is_some_and(|child| {
        HierarchicalKind::new(parent).contains(&HierarchicalKind::new(child))
    })
}

/// What one of the seven code action commands asks for.
pub struct Manual {
    pub message: String,
    pub trigger_action: &'static str,
    /// The filter as the providers' context reads it.
    pub filter: Option<Value>,
    pub auto_apply: Option<String>,
}

/// `codeActionCommands.js`: `None` when the command does nothing here.
pub fn command(id: &str, user: Option<&Value>, supported: &str, has_provider: bool) -> Option<Manual> {
    let kind_given = user.and_then(|u| u.get("kind")).and_then(Value::as_str);
    let message = |preferred: bool, what: &str| match (kind_given, preferred) {
        (Some(kind), true) => format!("No preferred {what} for '{kind}' available"),
        (Some(kind), false) => format!("No {what} for '{kind}' available"),
        (None, true) => format!("No preferred {what} available"),
        (None, false) => format!("No {what} available"),
    };
    let manual = |message: String, trigger_action, filter: Value, auto_apply: &str| Manual {
        message,
        trigger_action,
        filter: Some(filter),
        auto_apply: Some(auto_apply.to_string()),
    };
    match id {
        "editor.action.quickFix" => has_provider.then(|| Manual {
            message: "No code actions available".to_string(),
            trigger_action: "quick fix action",
            filter: None,
            auto_apply: None,
        }),
        "editor.action.codeAction" => has_provider.then(|| {
            let (kind, apply, preferred) = command_args(user, "", "ifSingle");
            manual(
                message(preferred, "code actions"),
                "other (default)",
                json!({
                    "include": kind,
                    "includeSourceActions": true,
                    "onlyIncludePreferredActions": preferred,
                }),
                &apply,
            )
        }),
        "editor.action.refactor" => has_provider.then(|| {
            let (kind, apply, preferred) = command_args(user, "refactor", "never");
            let include =
                if contains("refactor", Some(&kind)) { kind.as_str() } else { "@@none@@" };
            manual(
                message(preferred, "refactorings"),
                "refactor",
                json!({ "include": include, "onlyIncludePreferredActions": preferred }),
                &apply,
            )
        }),
        "editor.action.sourceAction" => has_provider.then(|| {
            let (kind, apply, preferred) = command_args(user, "source", "never");
            let include = if contains("source", Some(&kind)) { kind.as_str() } else { "@@none@@" };
            manual(
                message(preferred, "source actions"),
                "source action",
                json!({
                    "include": include,
                    "includeSourceActions": true,
                    "onlyIncludePreferredActions": preferred,
                }),
                &apply,
            )
        }),
        "editor.action.organizeImports" => supported_contains(supported, "source.organizeImports")
            .then(|| {
                manual(
                    "No organize imports action available".to_string(),
                    "organize imports",
                    json!({ "include": "source.organizeImports", "includeSourceActions": true }),
                    "ifSingle",
                )
            }),
        "editor.action.fixAll" => supported_contains(supported, "source.fixAll").then(|| {
            manual(
                "No fix all action available".to_string(),
                "fix all",
                json!({ "include": "source.fixAll", "includeSourceActions": true }),
                "ifSingle",
            )
        }),
        "editor.action.autoFix" => supported_contains(supported, "quickfix").then(|| {
            manual(
                "No auto fixes available".to_string(),
                "auto fix",
                json!({ "include": "quickfix", "onlyIncludePreferredActions": true }),
                "ifSingle",
            )
        }),
        _ => None,
    }
}

/// Whether a collection also looks at the other markers on the line.
pub fn nearby_wanted(trigger: i64, trigger_action: &str, include: Option<&str>) -> bool {
    trigger == TRIGGER_INVOKE
        && (trigger_action == "quick fix action"
            || include.is_some_and(|include| contains(include, Some("quickfix"))))
}

/// Whether the actions already hold a quick fix that is not from AI.
pub fn has_quick_fix(valid: &[ActionMeta]) -> bool {
    valid.iter().any(|a| !a.is_ai && contains("quickfix", a.kind.as_deref()))
}

/// The quick fixes of the other markers merged into those at the cursor
/// (`codeActionModel.js`). `found` is the set at the cursor, `markers`
/// each marker's end column and set; the result names `(set, index)`,
/// where set 0 is `found` and set `n` is marker `n - 1`.
pub fn nearby_merge(
    column: i64,
    found: &[(String, ActionMeta)],
    markers: &[(i64, Vec<(String, ActionMeta)>)],
) -> Vec<(usize, usize)> {
    let mut merged: Vec<(usize, usize)> = (0..found.len()).map(|i| (0, i)).collect();
    let mut distance = i64::MAX;
    for (set, (end_column, actions)) in markers.iter().enumerate() {
        if !actions.is_empty() {
            let added = (0..actions.len()).map(|i| (set + 1, i));
            if (column - end_column).abs() < distance {
                merged.splice(0..0, added);
            } else {
                merged.extend(added);
            }
        }
        distance = (column - end_column).abs();
    }
    let entry = |&(set, index): &(usize, usize)| match set {
        0 => &found[index],
        _ => &markers[set - 1].1[index],
    };
    let mut seen: Vec<&str> = Vec::new();
    merged.retain(|place| {
        let title = entry(place).0.as_str();
        let first = !seen.contains(&title);
        if first {
            seen.push(title);
        }
        first
    });
    let metas: Vec<ActionMeta> = merged.iter().map(|place| entry(place).1.clone()).collect();
    ca::sort_nearby(&metas).into_iter().map(|i| merged[i]).collect()
}

/// What a finished collection of an invoked trigger does.
#[derive(Debug, PartialEq, Eq)]
pub enum Invoked {
    /// Apply the first valid action without a menu.
    Apply,
    /// Say why the action that would have applied is disabled.
    Disabled,
    /// Say that there is nothing to do.
    Unavailable,
    List { include_disabled: bool },
}

/// `CodeActionController.update` for an invoked trigger.
/// `include_given` is whether the trigger asked for a kind.
pub fn invoked(
    include_given: bool,
    auto_apply: Option<&str>,
    valid: usize,
    all: usize,
    has_disabled: bool,
    has_context: bool,
) -> Invoked {
    if include_given {
        let (apply, invalid_would_apply) = ca::auto_apply_decision(auto_apply, valid, all);
        if apply && valid > 0 {
            return Invoked::Apply;
        }
        if invalid_would_apply && has_context && has_disabled {
            return Invoked::Disabled;
        }
    }
    if has_context && (all == 0 || (!include_given && valid == 0)) {
        return Invoked::Unavailable;
    }
    Invoked::List { include_disabled: include_given }
}

/// The lightbulb's look and place.
#[derive(Clone, Debug, Default)]
pub struct Bulb {
    /// `hidden`, `gutter` or `content`.
    pub placement: &'static str,
    pub icon: String,
    pub title: String,
    pub line: i64,
    pub column: i64,
    /// The line of the position the actions were asked for.
    pub position_line: i64,
}

/// What the lightbulb's placement reads from the editor.
pub struct BulbInput<'a> {
    pub has_text_focus: bool,
    pub enabled: &'a str,
    pub valid_count: usize,
    pub has_auto_fix: bool,
    pub has_ai_fix: bool,
    pub all_ai_fixes: bool,
    pub first_title: &'a str,
    pub line: i64,
    pub column: i64,
    pub position_line: i64,
    pub line_count: i64,
    pub tab_size: i64,
    pub space_width: f64,
    pub previous_line: Option<&'a str>,
    pub current_line: &'a str,
    pub next_line: Option<&'a str>,
    pub previous_folded: bool,
    pub next_folded: bool,
    /// The glyph margin classes of the line's other decorations.
    pub glyphs: &'a [String],
    pub mac: bool,
}

/// One row of the action menu.
#[derive(Clone, Debug)]
pub struct Row {
    /// The action's place in the host's list; `None` for a header.
    pub action: Option<usize>,
    pub label: String,
    pub disabled: bool,
    pub group: String,
    pub icon: Option<String>,
    pub can_preview: bool,
    pub preview_shown: bool,
    pub description: Option<String>,
}

impl Row {
    fn focusable(&self) -> bool {
        self.action.is_some() && !self.disabled
    }
}

/// What the action bar under the menu does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bar {
    /// A provider's documentation command, by its place.
    Command(usize),
    ToggleDisabled,
}

#[derive(Clone, Debug)]
pub struct Menu {
    pub serial: u32,
    pub rows: Vec<Row>,
    pub focused: i64,
    pub keyboard: bool,
    pub mouse: bool,
    pub scroll_top: f64,
    pub list_height: f64,
    pub typed: String,
    pub bar: Vec<(Bar, String, String)>,
    pub anchor: (f64, f64, f64, f64),
    pub include_disabled: bool,
    pub from_lightbulb: bool,
    suppress_blur_until: f64,
}

/// What a key pressed on the menu did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Key {
    pub handled: bool,
    /// The widget is to be redrawn.
    pub sync: bool,
    /// The focused row changed, so its ranges are highlighted.
    pub focused: bool,
    /// Accept the focused action; `true` asks for a preview.
    pub accept: Option<bool>,
    pub hide: bool,
    /// The typed prefix grew and its timer starts again.
    pub typed: bool,
}

#[derive(Default)]
pub struct Session {
    pub activated: bool,
    generation: u32,
    trigger: i64,
    /// The kinds the providers declare, joined with spaces.
    pub supported: String,
    pub show_disabled: bool,
    pub bulb: Option<Bulb>,
    /// A message at a line and column.
    pub message: Option<(String, i64, i64)>,
    pub menu: Option<Menu>,
    menus: u32,
    widget_created: bool,
}

impl Session {
    pub fn new() -> Session {
        Session::default()
    }

    /// True the first time.
    pub fn activate(&mut self) -> bool {
        !std::mem::replace(&mut self.activated, true)
    }

    /// Drops the running collection.
    pub fn cancel(&mut self) {
        self.generation += 1;
        self.trigger = 0;
    }

    /// A new collection: its number, and whether its result waits
    /// (an automatic one after an invoked one does).
    pub fn begin(&mut self, trigger: i64) -> (u32, bool) {
        let waits = self.trigger == TRIGGER_INVOKE && trigger == TRIGGER_AUTO;
        self.generation += 1;
        self.trigger = trigger;
        (self.generation, waits)
    }

    pub fn is_current(&self, generation: u32) -> bool {
        self.generation == generation
    }

    /// Places the lightbulb for a new set of actions.
    pub fn update_bulb(&mut self, input: &BulbInput) -> &'static str {
        let mut bulb =
            Bulb { placement: "hidden", position_line: input.position_line, ..Bulb::default() };
        if input.valid_count > 0 && input.has_text_focus && input.enabled != "off" {
            let own = |class: &str| {
                class.contains("codicon-gutter-lightbulb") || class.contains("codicon-gutter-sparkle")
            };
            let placement = ca::lightbulb_placement(
                input.line,
                input.column,
                input.line_count,
                ca::compute_indent_level(input.current_line, input.tab_size),
                input.space_width,
                input.previous_line,
                input.current_line,
                input.next_line,
                input.previous_folded,
                input.next_folded,
                input.glyphs.iter().any(|class| !own(class)),
            );
            let (placement, line, column) = match placement {
                ca::LightBulbPlacement::Hidden => ("hidden", 0, 0),
                ca::LightBulbPlacement::Gutter => ("gutter", input.line, 1),
                ca::LightBulbPlacement::Content { line, column } => ("content", line, column),
            };
            if placement != "hidden" {
                let info = ca::lightbulb_info(
                    input.valid_count,
                    input.has_auto_fix,
                    input.has_ai_fix,
                    input.all_ai_fixes,
                    input.first_title,
                    Some(if input.mac { "⌥⇧." } else { "Shift+Alt+." }),
                    Some(if input.mac { "⌘." } else { "Ctrl+." }),
                    placement == "gutter",
                );
                let text = |key: &str| {
                    let value = info.as_ref().and_then(|info| info.get(key));
                    value.and_then(Value::as_str).unwrap_or_default().to_string()
                };
                bulb.placement = placement;
                bulb.icon = text("icon");
                bulb.title = text("title");
                bulb.line = line;
                bulb.column = column;
            }
        }
        let placement = bulb.placement;
        self.bulb = Some(bulb);
        placement
    }

    pub fn hide_bulb(&mut self) {
        if let Some(bulb) = &mut self.bulb {
            bulb.placement = "hidden";
        }
    }

    pub fn bulb_placement(&self) -> &'static str {
        self.bulb.as_ref().map_or("", |bulb| bulb.placement)
    }

    /// Whether a left mouse down on a glyph margin line is on the bulb.
    pub fn gutter_hit(&self, button: i32, glyph_margin: bool, line: i64) -> bool {
        self.bulb.as_ref().is_some_and(|bulb| {
            bulb.placement == "gutter" && button == 0 && glyph_margin && bulb.line == line
        })
    }

    /// How far below the bulb's top the menu it opens starts.
    pub fn menu_offset(&self, line_height: f64) -> f64 {
        let above = self.bulb.as_ref().is_some_and(|bulb| bulb.line < bulb.position_line);
        (line_height / 3.0).floor() + if above { line_height } else { 0.0 }
    }

    /// Whether the list to show holds the disabled actions too.
    pub fn shows_all(&self, include_disabled: bool, valid: usize) -> bool {
        include_disabled && (self.show_disabled || valid == 0)
    }

    /// Opens the menu over `actions`, the list `shows_all` named.
    /// `documentation` holds the label and tooltip of each command.
    #[allow(clippy::too_many_arguments)]
    pub fn open_menu(
        &mut self,
        actions: &[(MenuAction, bool)],
        documentation: &[(String, String)],
        include_disabled: bool,
        from_lightbulb: bool,
        valid: usize,
        all: usize,
        anchor: (f64, f64, f64, f64),
        mac: bool,
    ) -> bool {
        if actions.is_empty() {
            return false;
        }
        let listed: Vec<MenuAction> = actions.iter().map(|(action, _)| action.clone()).collect();
        let organize = if mac { "⇧⌥O" } else { "Shift+Alt+O" };
        let candidates =
            [("source.organizeImports".to_string(), false, organize.to_string())];
        let rows: Vec<Row> = menu_items(&listed, true)
            .iter()
            .map(|item| {
                let text = |key: &str| item.get(key).and_then(Value::as_str);
                let index = item.get("index").and_then(Value::as_u64).map(|i| i as usize);
                let Some(index) = index else {
                    return Row {
                        action: None,
                        label: text("title").unwrap_or_default().to_string(),
                        disabled: false,
                        group: String::new(),
                        icon: None,
                        can_preview: false,
                        preview_shown: false,
                        description: None,
                    };
                };
                let (action, preferred) = &actions[index];
                let kind = action.kind.as_deref();
                let previews = ["refactor.extract", "refactor.inline", "refactor.rewrite",
                    "refactor.move", "source"]
                    .iter()
                    .any(|parent| contains(parent, kind));
                Row {
                    action: Some(index),
                    label: text("label").unwrap_or_default().to_string(),
                    disabled: item.get("disabled").and_then(Value::as_bool).unwrap_or(false),
                    group: text("groupTitle").unwrap_or_default().to_string(),
                    icon: text("icon").map(str::to_string),
                    can_preview: action.edit_count > 0 || previews,
                    preview_shown: false,
                    description: keybinding_label(&candidates, kind, *preferred),
                }
            })
            .collect();
        let mut bar = Vec::new();
        if !from_lightbulb {
            for (index, (label, tooltip)) in documentation.iter().enumerate() {
                let aria = if tooltip.is_empty() { label } else { tooltip };
                bar.push((Bar::Command(index), label.clone(), aria.clone()));
            }
            if include_disabled && valid > 0 && all != valid {
                let label = if self.show_disabled { "Hide Disabled" } else { "Show Disabled" };
                bar.push((Bar::ToggleDisabled, label.to_string(), label.to_string()));
            }
        }
        self.menus += 1;
        self.menu = Some(Menu {
            serial: self.menus,
            focused: rows.iter().position(Row::focusable).map_or(-1, |i| i as i64),
            list_height: rows.len() as f64 * ROW_HEIGHT,
            rows,
            keyboard: false,
            mouse: false,
            scroll_top: 0.0,
            typed: String::new(),
            bar,
            anchor,
            include_disabled,
            from_lightbulb,
            suppress_blur_until: 0.0,
        });
        true
    }

    /// True when there was a menu.
    pub fn hide_menu(&mut self) -> bool {
        self.menu.take().is_some()
    }

    /// The host's action on the focused row.
    pub fn focused_action(&self) -> Option<usize> {
        let menu = self.menu.as_ref()?;
        menu.rows.get(usize::try_from(menu.focused).ok()?)?.action
    }

    fn focus(menu: &mut Menu, index: i64, keyboard: bool) -> bool {
        if index == menu.focused {
            return false;
        }
        menu.focused = index;
        menu.keyboard = keyboard;
        menu.mouse = !keyboard;
        let top = index as f64 * ROW_HEIGHT;
        if top < menu.scroll_top {
            menu.scroll_top = top;
        } else if top + ROW_HEIGHT > menu.scroll_top + menu.list_height {
            menu.scroll_top = top + ROW_HEIGHT - menu.list_height;
        }
        true
    }

    fn step(menu: &mut Menu, delta: i64, out: &mut Key) {
        let focusable: Vec<i64> = menu
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.focusable())
            .map(|(i, _)| i as i64)
            .collect();
        if focusable.is_empty() {
            return;
        }
        let at = focusable.iter().position(|&i| i == menu.focused).map_or(-1, |i| i as i64);
        let next = focusable[(at + delta).rem_euclid(focusable.len() as i64) as usize];
        menu.keyboard = true;
        menu.mouse = false;
        out.focused = Session::focus(menu, next, true);
        out.sync = true;
    }

    /// The menu's keys (`actionList.js` and the action widget).
    #[allow(clippy::too_many_arguments)]
    pub fn key(
        &mut self,
        key: &str,
        code: &str,
        alt: bool,
        shift: bool,
        ctrl: bool,
        meta: bool,
        mac: bool,
    ) -> Key {
        let mut out = Key::default();
        let Some(menu) = &mut self.menu else { return out };
        if !menu.keyboard && ["ArrowDown", "ArrowUp", "Enter", "Escape", " "].contains(&key) {
            menu.keyboard = true;
            menu.mouse = false;
            out.sync = true;
        }
        let modifier = if mac { meta } else { ctrl };
        out.handled = true;
        match key {
            "ArrowDown" if !alt && !shift => Session::step(menu, 1, &mut out),
            "ArrowUp" if !alt && !shift => Session::step(menu, -1, &mut out),
            "Enter" if !alt && !shift => out.accept = Some(modifier),
            _ if code == "Period" && modifier && !shift && !alt => out.accept = Some(false),
            "Escape" if !modifier && !alt => out.hide = true,
            " " if !modifier && !alt && !shift => out.accept = Some(false),
            "ArrowLeft" | "ArrowRight" | "Home" | "End" | "PageUp" | "PageDown"
                if !modifier && !alt => {}
            _ if key.encode_utf16().count() == 1 && !modifier && !alt && !ctrl && !meta => {
                menu.typed.push_str(&key.to_lowercase());
                out.typed = true;
                let count = menu.rows.len() as i64;
                for step in 1..=count {
                    let index = (menu.focused + step) % count;
                    let row = &menu.rows[index as usize];
                    if row.focusable() && row.label.to_lowercase().starts_with(&menu.typed) {
                        out.focused = Session::focus(menu, index, true);
                        out.sync |= out.focused;
                        break;
                    }
                }
            }
            _ => out.handled = false,
        }
        out
    }

    pub fn clear_typed(&mut self) {
        if let Some(menu) = &mut self.menu {
            menu.typed.clear();
        }
    }

    /// The mouse moved over a row.
    pub fn hover(&mut self, index: i64) -> Key {
        let mut out = Key::default();
        let Some(menu) = &mut self.menu else { return out };
        let focused = menu.focused;
        let Some(row) = usize::try_from(index).ok().and_then(|i| menu.rows.get_mut(i)) else {
            return out;
        };
        if row.focusable() {
            if row.can_preview && !row.preview_shown {
                row.preview_shown = true;
                out.sync = index == focused;
            }
            out.focused = Session::focus(menu, index, false);
            out.sync |= out.focused;
        }
        out
    }

    /// A click on a row; true when its action is to be accepted.
    pub fn click(&mut self, index: i64) -> bool {
        let Some(menu) = &mut self.menu else { return false };
        let row = usize::try_from(index).ok().and_then(|i| menu.rows.get(i));
        if !row.is_some_and(Row::focusable) {
            return false;
        }
        menu.focused = index;
        true
    }

    /// A click on the action bar. Switching the disabled actions is
    /// done here; the host then opens the menu again.
    pub fn bar(&mut self, index: usize) -> Option<Bar> {
        let bar = self.menu.as_ref()?.bar.get(index)?.0.clone();
        if bar == Bar::ToggleDisabled {
            self.show_disabled = !self.show_disabled;
        }
        Some(bar)
    }

    pub fn mouse_down(&mut self, now: f64) {
        if let Some(menu) = &mut self.menu {
            menu.suppress_blur_until = now + 1000.0;
        }
    }

    pub fn menu_serial(&self) -> Option<u32> {
        self.menu.as_ref().map(|menu| menu.serial)
    }

    /// Whether the blur seen on menu `serial` still closes it.
    pub fn blur_closes(&self, serial: u32, now: f64) -> bool {
        self.menu.as_ref().is_some_and(|m| m.serial == serial && now >= m.suppress_blur_until)
    }

    /// True when the scroll position may have changed.
    pub fn wheel(&mut self, delta: f64) -> bool {
        let Some(menu) = &mut self.menu else { return false };
        let max = (menu.rows.len() as f64 * ROW_HEIGHT - menu.list_height).max(0.0);
        menu.scroll_top = (menu.scroll_top + delta).max(0.0).min(max);
        true
    }

    /// The height the view gave the list.
    pub fn set_list_height(&mut self, height: f64) {
        if let Some(menu) = &mut self.menu {
            menu.list_height = height;
        }
    }

    /// Back to nothing shown, as when the model goes away.
    pub fn detach(&mut self) {
        self.cancel();
        self.supported.clear();
        self.message = None;
        self.menu = None;
        self.hide_bulb();
    }

    /// What the widget draws, or `None` when there is nothing to draw
    /// and there never was. `bulb_at` and `message_at` are the caret
    /// positions, relative to the editor, of the bulb's and the
    /// message's places.
    pub fn view(
        &mut self,
        bulb_at: Option<(f64, f64)>,
        message_at: Option<(f64, f64)>,
        editor_width: f64,
        body: (f64, f64),
        focus: bool,
        mac: bool,
    ) -> Option<Value> {
        let round = |value: f64| (value + 0.5).floor();
        let lightbulb = self
            .bulb
            .as_ref()
            .filter(|bulb| bulb.placement == "content")
            .zip(bulb_at)
            .map(|(bulb, (left, top))| {
                json!({
                    "iconClass": bulb.icon, "title": bulb.title,
                    "left": round(left), "top": round(top), "editorWidth": editor_width,
                })
            });
        let message = self.message.as_ref().zip(message_at).map(|((text, ..), (left, top))| {
            json!({
                "text": text, "left": round(left), "top": round(top), "editorWidth": editor_width,
            })
        });
        let menu = self.menu.as_ref().map(|menu| {
            let preview = if mac { "⌘Enter" } else { "Ctrl+Enter" };
            let items: Vec<Value> = menu
                .rows
                .iter()
                .map(|row| {
                    if row.action.is_none() {
                        return json!({ "kind": "header", "label": row.label });
                    }
                    let title = if row.disabled {
                        row.label.clone()
                    } else if row.preview_shown {
                        format!("Enter to Apply, {preview} to Preview")
                    } else {
                        "Enter to Apply".to_string()
                    };
                    let mut item = Map::new();
                    item.insert("kind".into(), json!("action"));
                    item.insert("label".into(), json!(row.label));
                    item.insert("ariaLabel".into(), json!(format!("{}, {}", row.label, row.group)));
                    item.insert("title".into(), json!(title));
                    let icon = row.icon.as_deref().unwrap_or("codicon codicon-light-bulb");
                    item.insert("iconClass".into(), json!(icon));
                    let color = row
                        .icon
                        .is_none()
                        .then_some("var(--vscode-editorLightBulb-foreground)");
                    item.insert("iconColor".into(), json!(color));
                    item.insert("description".into(), json!(row.description));
                    item.insert("disabled".into(), json!(row.disabled));
                    Value::Object(item)
                })
                .collect();
            let bar: Vec<Value> = menu
                .bar
                .iter()
                .map(|(_, label, aria)| json!({ "label": label, "ariaLabel": aria }))
                .collect();
            json!({
                "items": items,
                "focusedIndex": menu.focused,
                "keyboardNavigation": menu.keyboard,
                "mouseNavigation": menu.mouse,
                "scrollTop": menu.scroll_top,
                "anchorX": menu.anchor.0,
                "anchorY": menu.anchor.1,
                "anchorWidth": menu.anchor.2,
                "anchorHeight": menu.anchor.3,
                "bodyWidth": body.0,
                "bodyHeight": body.1,
                "actionBar": bar,
                "focus": focus,
            })
        });
        if lightbulb.is_none() && menu.is_none() && message.is_none() && !self.widget_created {
            return None;
        }
        self.widget_created = true;
        Some(json!({ "lightbulb": lightbulb, "menu": menu, "message": message }))
    }

    pub fn widget_created(&self) -> bool {
        self.widget_created
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(title: &str, kind: &str, disabled: Option<&str>) -> (MenuAction, bool) {
        let action = MenuAction {
            title: title.to_string(),
            kind: Some(kind.to_string()),
            disabled: disabled.map(str::to_string),
            ..MenuAction::default()
        };
        (action, false)
    }

    fn open(session: &mut Session, actions: &[(MenuAction, bool)]) {
        let all = actions.len();
        let valid = actions.iter().filter(|(a, _)| a.disabled.is_none()).count();
        assert!(session.open_menu(actions, &[], true, false, valid, all, (0.0, 0.0, 0.0, 0.0), false));
    }

    #[test]
    fn commands_need_providers_or_declared_kinds() {
        assert!(command("editor.action.quickFix", None, "", false).is_none());
        assert!(command("editor.action.fixAll", None, "quickfix", true).is_none());
        let user = json!({ "kind": "quickfix", "preferred": true });
        let refactor = command("editor.action.refactor", Some(&user), "", true).unwrap();
        assert_eq!(refactor.message, "No preferred refactorings for 'quickfix' available");
        assert_eq!(refactor.filter.unwrap()["include"], "@@none@@");
    }

    #[test]
    fn an_invoked_trigger_applies_reports_or_lists() {
        assert_eq!(invoked(true, Some("ifSingle"), 1, 1, false, true), Invoked::Apply);
        assert_eq!(invoked(true, Some("ifSingle"), 0, 1, true, true), Invoked::Disabled);
        assert_eq!(invoked(false, None, 0, 1, true, true), Invoked::Unavailable);
        assert_eq!(invoked(true, None, 0, 1, true, true), Invoked::List { include_disabled: true });
    }

    #[test]
    fn an_automatic_collection_after_an_invoked_one_waits() {
        let mut session = Session::new();
        let (first, waits) = session.begin(TRIGGER_INVOKE);
        assert!(!waits);
        let (second, waits) = session.begin(TRIGGER_AUTO);
        assert!(waits && !session.is_current(first) && session.is_current(second));
    }

    #[test]
    fn keys_move_over_enabled_rows_and_type_to_jump() {
        let mut session = Session::new();
        open(&mut session, &[
            action("Alpha", "quickfix", None),
            action("Beta", "quickfix", Some("no")),
            action("Gamma", "quickfix", None),
        ]);
        // Row 0 is the group header, disabled actions are listed here.
        assert_eq!(session.focused_action(), Some(0));
        session.key("ArrowDown", "ArrowDown", false, false, false, false, false);
        assert_eq!(session.focused_action(), Some(2));
        session.key("ArrowDown", "ArrowDown", false, false, false, false, false);
        assert_eq!(session.focused_action(), Some(0));
        let key = session.key("g", "KeyG", false, false, false, false, false);
        assert!(key.handled && key.typed && key.focused);
        assert_eq!(session.focused_action(), Some(2));
        let key = session.key("Enter", "Enter", false, false, true, false, false);
        assert_eq!(key.accept, Some(true));
    }

    #[test]
    fn nearby_fixes_are_merged_once_by_title() {
        let entry = |title: &str, preferred: bool| {
            (title.to_string(), ActionMeta { is_preferred: preferred, ..ActionMeta::default() })
        };
        let found = vec![entry("a", false)];
        let markers = vec![(3, vec![entry("b", false), entry("a", false)]), (20, vec![entry("c", true)])];
        assert_eq!(nearby_merge(2, &found, &markers), vec![(2, 0), (1, 0), (1, 1)]);
    }
}
