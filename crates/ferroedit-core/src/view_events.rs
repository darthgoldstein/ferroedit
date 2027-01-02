//! Which of the editor's features hear an event from its view, in what
//! order, and what ends it there.

use serde::{Deserialize, Serialize};

/// An event from the view and what the editor holds that decides its
/// way. Each event reads the fields it has.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Event {
    #[serde(rename = "type")]
    pub kind: String,
    pub key: String,
    pub ctrl: bool,
    pub shift: bool,
    pub buttons: u32,
    // Where a pointer event is.
    pub in_sticky_widget: bool,
    pub in_floating_menu: bool,
    pub in_inline_progress: bool,
    pub in_standalone_color_picker: bool,
    pub in_find_widget: bool,
    pub in_suggest_widget: bool,
    pub in_code_action_widget: bool,
    pub in_rename_widget: bool,
    pub in_parameter_hints_widget: bool,
    pub in_code_lens_widget: bool,
    pub in_goto_widget: bool,
    pub in_hover_widget: bool,
    pub in_light_bulb: bool,
    pub color_decorator: bool,
    pub sticky_line_index: Option<i64>,
    pub state: State,
}

/// The editor's side of it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct State {
    pub mac: bool,
    /// A sticky line has the focus.
    pub sticky_focused: bool,
    /// The sticky line hovered, and the one showing where its range
    /// ends; -1 for none.
    pub sticky_hover: i64,
    pub sticky_show_end: i64,
    /// A color picker on its own is open, is drawn, has the focus.
    pub color_open: bool,
    pub color_rendered: bool,
    pub color_focused: bool,
    /// The view zone under the press takes no press.
    pub zone_suppresses: bool,
    /// The press is over the peek or message widget.
    pub over_goto_widget: bool,
    /// A middle-button scroll has moved.
    pub middle_scrolled: bool,
    /// The light bulb shows beside the text.
    pub bulb_in_content: bool,
    /// A press or drag is under way.
    pub mouse_operation: bool,
    pub inside_editor: bool,
    /// The definition link is from the keyboard.
    pub link_keyboard: bool,
    pub inlay_hint_active: bool,
    pub context_menu: bool,
    pub wheel_zoom: bool,
}

/// What ends the event's way at a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Stop {
    /// The step says the event is taken.
    IfTaken,
    /// The step's answer is the event's.
    Always,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub name: &'static str,
    pub stop: Option<Stop>,
    /// Passed over once a press's release has opened a link.
    pub unless_link: bool,
    pub values: Vec<i64>,
}

fn run(name: &'static str) -> Step {
    Step { name, stop: None, unless_link: false, values: Vec::new() }
}

/// A step that may take the event.
fn may_take(name: &'static str) -> Step {
    Step { stop: Some(Stop::IfTaken), ..run(name) }
}

/// The step whose answer is the event's.
fn answer(name: &'static str) -> Step {
    Step { stop: Some(Stop::Always), ..run(name) }
}

/// The event is taken, with nothing more to do.
fn taken() -> Step {
    answer("taken")
}

pub fn route(event: &Event) -> Vec<Step> {
    match event.kind.as_str() {
        "keydown" => key_down(event),
        "keyup" => key_up(event),
        "mousedown" => mouse_down(event),
        "click" => click(event),
        "mousemove" => mouse_move(event),
        "mouseup" => mouse_up(event),
        "contextmenu" => context_menu(event),
        "wheel" => wheel(event),
        "resize" => resize(),
        _ => Vec::new(),
    }
}

fn key_down(event: &Event) -> Vec<Step> {
    let state = &event.state;
    let mut steps = vec![run("mouseOperationKeyDown"), run("middleCancel")];
    // A focused sticky line takes the keys that move among them.
    let sticky = state.sticky_focused.then(|| match event.key.as_str() {
        "ArrowDown" => Some("stickyNext"),
        "ArrowUp" => Some("stickyPrevious"),
        "Enter" => Some("stickyGoTo"),
        "Escape" => Some("stickySelectEditor"),
        _ => None,
    });
    if let Some(command) = sticky.flatten() {
        steps.push(answer(command));
    } else if state.color_rendered && event.key == "Escape" {
        steps.extend([run("colorHide"), taken()]);
    } else if state.color_focused && event.key == "Enter" {
        steps.extend([run("colorInsert"), taken()]);
    } else {
        steps.extend([
            run("contributionsReady"),
            run("flushModelEvents"),
            run("linksKey"),
            run("hoverKeyDown"),
            answer("keybindings"),
        ]);
    }
    steps
}

fn key_up(event: &Event) -> Vec<Step> {
    let state = &event.state;
    let key = event.key.as_str();
    let mut steps = vec![run("dragKeyUp")];
    if key == "Shift" && state.sticky_show_end != -1 {
        steps.push(run("stickyHideEnd"));
    }
    steps.push(run("linksKey"));
    // Releasing the definition link's trigger key cancels the link.
    if key == (if state.mac { "Meta" } else { "Control" }) && !state.link_keyboard {
        steps.push(run("clearDefinitionLink"));
    }
    if matches!(key, "Control" | "Meta" | "Alt") && state.inlay_hint_active {
        steps.push(run("inlayHintDeactivate"));
    }
    steps
}

fn mouse_down(event: &Event) -> Vec<Step> {
    let mut steps = vec![may_take("middleDown")];
    if event.in_sticky_widget
        || event.in_floating_menu
        || event.in_inline_progress
        || event.state.zone_suppresses
    {
        steps.push(taken());
        return steps;
    }
    if event.in_standalone_color_picker {
        return steps;
    }
    steps.push(run("formatContributionsReady"));
    // Widgets with their own presses.
    if event.in_find_widget
        || event.in_suggest_widget
        || event.in_code_action_widget
        || event.in_rename_widget
        || event.in_parameter_hints_widget
        || event.in_code_lens_widget
    {
        return steps;
    }
    steps.extend([run("inlayHintsDown"), run("linksDown")]);
    if event.in_goto_widget || event.state.over_goto_widget {
        return steps;
    }
    steps.extend([
        may_take("definitionLinkDown"),
        may_take("codeActionGutterDown"),
        run("hoverDown"),
        run("colorDown"),
    ]);
    if event.in_hover_widget {
        return steps;
    }
    // The press places the cursor before `onMouseDown` fires.
    steps.extend([run("contributionsReady"), run("flushModelEvents"), answer("press")]);
    steps
}

fn click(event: &Event) -> Vec<Step> {
    if event.in_inline_progress {
        vec![run("cancelInlineProgress"), taken()]
    } else if event.in_sticky_widget {
        vec![run("stickyClick"), taken()]
    } else {
        Vec::new()
    }
}

fn mouse_move(event: &Event) -> Vec<Step> {
    let state = &event.state;
    let mut steps = vec![run("middleMove")];
    let line = event.sticky_line_index.filter(|_| event.in_sticky_widget).unwrap_or(-1);
    let show_end = if event.shift { line } else { -1 };
    if line != state.sticky_hover || show_end != state.sticky_show_end {
        steps.push(Step { values: vec![line, show_end], ..run("stickyHover") });
    }
    if event.in_light_bulb && event.buttons & 1 == 1 && state.bulb_in_content {
        steps.push(run("hideLightbulb"));
    }
    steps.extend([run("inlayHintsMove"), run("linksMove")]);
    if event.color_decorator && state.color_open {
        steps.push(run("colorHide"));
    }
    steps.extend([run("hoverMove"), run("definitionLinkMove")]);
    // `onMouseMove` is for moves over the editor with no press or
    // drag under way; those go to the operation.
    if !state.mouse_operation && state.inside_editor {
        steps.push(run("fireMouseMove"));
    }
    steps.push(answer("drag"));
    steps
}

fn mouse_up(event: &Event) -> Vec<Step> {
    let mut steps = Vec::new();
    if event.state.middle_scrolled {
        steps.push(run("middleCancel"));
    }
    let unless_link = |step: Step| Step { unless_link: true, ..step };
    steps.extend([
        run("linksUp"),
        unless_link(may_take("inlayHintsUp")),
        run("hoverUp"),
        run("foldingUp"),
        unless_link(may_take("definitionLinkUp")),
        run("release"),
        answer("linkOpened"),
    ]);
    steps
}

fn context_menu(event: &Event) -> Vec<Step> {
    let mut steps = vec![
        run("hideContentHover"),
        run("hideGlyphHover"),
        run("fireContextMenu"),
        run("cursorForMenu"),
    ];
    if event.state.context_menu {
        steps.push(run("showContextMenu"));
    }
    steps.push(taken());
    steps
}

fn wheel(event: &Event) -> Vec<Step> {
    if event.ctrl && event.state.wheel_zoom {
        vec![run("zoom"), taken()]
    } else {
        Vec::new()
    }
}

fn resize() -> Vec<Step> {
    [
        "hideCodeActionMenu",
        "syncWindow",
        "fireLayout",
        "codeActionRelayout",
        "codeLensResolve",
        "parameterHintsSync",
        "codeLensSync",
        "inlineGhostSync",
    ]
    .map(run)
    .to_vec()
}

/// The font size after a notch of the zooming wheel.
pub fn zoomed_font_size(size: f64, delta_y: f64) -> f64 {
    (size + if delta_y < 0.0 { 1.0 } else { -1.0 }).clamp(6.0, 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(event: &Event) -> Vec<&'static str> {
        route(event).iter().map(|step| step.name).collect()
    }

    fn event(kind: &str) -> Event {
        let state = State { sticky_hover: -1, sticky_show_end: -1, ..State::default() };
        Event { kind: kind.into(), state, ..Event::default() }
    }

    #[test]
    fn a_focused_sticky_line_takes_its_keys_only() {
        let mut down = event("keydown");
        down.state.sticky_focused = true;
        down.key = "ArrowUp".into();
        assert_eq!(names(&down), ["mouseOperationKeyDown", "middleCancel", "stickyPrevious"]);
        down.key = "a".into();
        assert_eq!(names(&down).last(), Some(&"keybindings"));
    }

    #[test]
    fn a_press_in_a_widget_goes_no_further() {
        let mut press = event("mousedown");
        press.in_find_widget = true;
        assert_eq!(names(&press), ["middleDown", "formatContributionsReady"]);
        press.in_find_widget = false;
        press.in_sticky_widget = true;
        assert_eq!(names(&press), ["middleDown", "taken"]);
    }

    #[test]
    fn a_move_hovers_the_sticky_line_and_is_quiet_while_dragging() {
        let mut moved = event("mousemove");
        moved.in_sticky_widget = true;
        moved.sticky_line_index = Some(2);
        moved.state.mouse_operation = true;
        moved.state.inside_editor = true;
        let steps = route(&moved);
        assert_eq!(steps[1].name, "stickyHover");
        assert_eq!(steps[1].values, [2, -1]);
        assert!(!names(&moved).contains(&"fireMouseMove"));
    }

    #[test]
    fn a_zoom_stays_in_bounds() {
        assert_eq!(zoomed_font_size(14.0, -1.0), 15.0);
        assert_eq!(zoomed_font_size(6.0, 1.0), 6.0);
        assert_eq!(zoomed_font_size(100.0, -1.0), 100.0);
    }
}
