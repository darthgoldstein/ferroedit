//! The state and rules of one editor's content hover
//! (`contentHoverController.js`, `contentHoverWidgetWrapper.js` and
//! `hoverOperation.js`): when a hover starts, what it keeps while the
//! mouse moves, when a computed result is shown, and what the keys do on
//! the focused widget.
//!
//! The shell calls the providers, keeps the part objects and runs the
//! timers. It refers to a part by a number of its own, and to an
//! operation by the number the session gave it.

use crate::hover::distance_to_rectangle;

/// A range as `(start line, start column, end line, end column)`.
pub type Span = (i64, i64, i64, i64);

/// `(left, top, width, height)` in viewport pixels.
pub type Rect = (f64, f64, f64, f64);

/// What a hover is about.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Anchor {
    pub range: Span,
    /// An inlay hint: the number of its item and of the label part.
    pub inlay: Option<(i64, i64)>,
    /// Where the mouse was, when the mouse started it.
    pub mouse: Option<(f64, f64)>,
}

/// What a mouse move does to the content hover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    /// The mouse left the editor.
    Leave,
    /// It left the editor for the widget.
    LeaveToWidget,
    /// A button is held down outside the widget.
    Drag,
    /// The shown hover stays.
    Keep,
    /// React after the hiding delay.
    Delay,
    React,
}

/// What showing at an anchor means for the shown hover.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Showing {
    /// Whether a hover shows or will show.
    pub shows: bool,
    /// The shown result goes away.
    pub clear: bool,
    /// The parts of the shown result that stay for the new anchor.
    pub keep: Option<Vec<u32>>,
    /// Start a computation, keeping the widget visible if `true`.
    pub start: Option<bool>,
}

/// The waits of a new computation, in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Start {
    pub seq: u32,
    /// `None` computes at once.
    pub first_wait: Option<u64>,
    pub loading_after: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Idle,
    FirstWait,
    SecondWait,
    Waiting,
    Loading,
}

#[derive(Debug, Default)]
struct Operation {
    seq: u32,
    anchor: Anchor,
    source: i32,
    phase: Phase,
    sync_done: bool,
    async_done: bool,
    /// Asynchronous participants still computing.
    pending: u32,
}

/// A result as the shell is to show it.
#[derive(Clone, Debug)]
pub struct Fired {
    /// The `Loading...` part goes with it.
    pub loading: bool,
    pub complete: bool,
}

/// What the session keeps about the shown result.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    pub anchor: Anchor,
    pub source: i32,
    pub insist: bool,
    pub complete: bool,
    /// The line the widget stands at.
    pub show_line: i64,
    /// `(number, range)` of each part.
    pub parts: Vec<(u32, Span)>,
}

#[derive(Debug, Default)]
pub struct Session {
    seq: u32,
    operation: Option<Operation>,
    pub shown: Option<Shown>,
    pub mouse_down: bool,
    /// The widget holds the focus.
    pub focused: bool,
    pub focused_part: i64,
    chord: bool,
    closest: Option<f64>,
    /// The widget, relative to the editor.
    pub placement: Option<Rect>,
    /// The size the user dragged the widget to.
    pub resized: (f64, f64),
    /// The last marker looked at for quick fixes, and whether it had any.
    recent_marker: Option<(String, bool)>,
}

impl Session {
    pub fn new() -> Session {
        Session { focused_part: -1, ..Session::default() }
    }

    // -- Mouse -----------------------------------------------------------

    /// Whether the point is on the widget, 3px inside its edge.
    pub fn on_widget(&self, x: f64, y: f64, origin: (f64, f64)) -> bool {
        let Some((left, top, width, height)) = self.placement.filter(|_| self.shown.is_some()) else {
            return false;
        };
        let (left, top) = (origin.0 + left, origin.1 + top);
        x >= left + 3.0 && x <= left + width + 2.0 - 3.0 && y >= top + 3.0 && y <= top + height + 2.0 - 3.0
    }

    /// `_shouldKeepCurrentHover`.
    fn keeps(&self, x: f64, y: f64, origin: (f64, f64), sticky: bool) -> bool {
        self.shown.as_ref().is_some_and(|shown| {
            self.focused || (sticky && shown.source == 2) || (sticky && self.on_widget(x, y, origin))
        })
    }

    /// `_onEditorMouseMove`.
    #[allow(clippy::too_many_arguments)]
    pub fn mouse_move(
        &self,
        x: f64,
        y: f64,
        editor: Rect,
        in_widget: bool,
        sticky: bool,
        hiding_delay: i64,
    ) -> Move {
        let (left, top, width, height) = editor;
        let inside = x >= left && x <= left + width && y >= top && y <= top + height;
        if !inside && !in_widget {
            return if self.on_widget(x, y, (left, top)) { Move::LeaveToWidget } else { Move::Leave };
        }
        if self.mouse_down && !in_widget {
            return Move::Drag;
        }
        if self.keeps(x, y, (left, top), sticky) {
            return Move::Keep;
        }
        if self.shown.is_some() && sticky && hiding_delay > 0 {
            return Move::Delay;
        }
        Move::React
    }

    /// `isMouseGettingCloser`: the first move only notes where it was.
    fn getting_closer(&mut self, x: f64, y: f64, origin: (f64, f64)) -> bool {
        let (Some(shown), Some((left, top, width, height))) = (&mut self.shown, self.placement) else {
            return false;
        };
        let Some((from_x, from_y)) = shown.anchor.mouse else {
            shown.anchor.mouse = Some((x, y));
            return false;
        };
        let (left, top) = (origin.0 + left, origin.1 + top);
        let closest = *self
            .closest
            .get_or_insert_with(|| distance_to_rectangle(from_x, from_y, left, top, width, height));
        let distance = distance_to_rectangle(x, y, left, top, width, height);
        if distance > closest + 4.0 {
            return false;
        }
        self.closest = Some(closest.min(distance));
        true
    }

    /// `_startShowingOrUpdateHover`.
    pub fn show(
        &mut self,
        anchor: Option<&Anchor>,
        mouse: Option<(f64, f64)>,
        origin: (f64, f64),
        sticky: bool,
    ) -> Showing {
        if self.shown.is_none() {
            return match anchor {
                Some(_) => Showing { shows: true, start: Some(false), ..Showing::default() },
                None => Showing::default(),
            };
        }
        let closer = mouse.is_some_and(|(x, y)| self.getting_closer(x, y, origin));
        if sticky && closer {
            return Showing { shows: true, start: anchor.map(|_| true), ..Showing::default() };
        }
        let Some(anchor) = anchor else { return Showing { clear: true, ..Showing::default() } };
        let Some(shown) = &self.shown else { return Showing::default() };
        if anchor.range == shown.anchor.range {
            return Showing { shows: true, ..Showing::default() };
        }
        if shown.show_line != anchor.range.0 {
            return Showing { shows: true, clear: true, start: Some(false), ..Showing::default() };
        }
        // The parts that cover the new anchor too.
        let keep: Vec<u32> = shown
            .parts
            .iter()
            .filter(|(_, r)| r.1 <= anchor.range.1 && r.3 >= anchor.range.3 && r.0 == anchor.range.0)
            .map(|&(key, _)| key)
            .collect();
        let keep = (keep.len() != shown.parts.len()).then_some(keep);
        Showing { shows: true, keep, start: Some(false), ..Showing::default() }
    }

    // -- The computation -------------------------------------------------

    /// `startOperationIfNecessary`. `None` when the running one is for
    /// the same thing.
    pub fn start(&mut self, anchor: &Anchor, mode: i32, source: i32, delay: i64) -> Option<Start> {
        if self.operation.as_ref().is_some_and(|op| {
            op.source == source && op.anchor.range == anchor.range && op.anchor.inlay == anchor.inlay
        }) {
            return None;
        }
        self.seq += 1;
        let automatic = mode == 0;
        self.operation = Some(Operation {
            seq: self.seq,
            anchor: anchor.clone(),
            source,
            phase: if automatic { Phase::FirstWait } else { Phase::Idle },
            ..Operation::default()
        });
        let delay = delay.max(0) as u64;
        Some(Start {
            seq: self.seq,
            first_wait: automatic.then_some(delay / 2),
            loading_after: automatic.then_some(3 * delay),
        })
    }

    pub fn cancel(&mut self) {
        self.operation = None;
    }

    pub fn is_current(&self, seq: u32) -> bool {
        self.operation.as_ref().is_some_and(|op| op.seq == seq)
    }

    fn operation_mut(&mut self, seq: u32) -> Option<&mut Operation> {
        self.operation.as_mut().filter(|op| op.seq == seq)
    }

    /// The first wait is over and the participants start. Answers how long
    /// until the synchronous ones run, unless they already did.
    pub fn trigger_async(&mut self, seq: u32, delay: i64) -> Option<u64> {
        let op = self.operation_mut(seq)?;
        op.phase = Phase::SecondWait;
        let delay = delay.max(0) as u64;
        (!op.sync_done).then_some(delay - delay / 2)
    }

    /// How many asynchronous participants there are.
    pub fn expect(&mut self, seq: u32, participants: u32) {
        if let Some(op) = self.operation_mut(seq) {
            op.pending = participants;
            op.async_done = participants == 0;
        }
    }

    /// One asynchronous participant is done. Answers whether the result is
    /// now to be sent.
    pub fn participant_done(&mut self, seq: u32) -> bool {
        let Some(op) = self.operation_mut(seq) else { return false };
        op.pending = op.pending.saturating_sub(1);
        if op.pending > 0 {
            return false;
        }
        op.async_done = true;
        let waiting = matches!(op.phase, Phase::Waiting | Phase::Loading);
        if waiting {
            op.phase = Phase::Idle;
        }
        waiting
    }

    /// The asynchronous part of a one-participant computation is done.
    pub fn all_done(&mut self, seq: u32) {
        if let Some(op) = self.operation_mut(seq) {
            op.async_done = true;
            if matches!(op.phase, Phase::Waiting | Phase::Loading) {
                op.phase = Phase::Idle;
            }
        }
    }

    /// Whether the synchronous participants are to run now.
    pub fn trigger_sync(&mut self, seq: u32) -> bool {
        match self.operation_mut(seq) {
            Some(op) if !op.sync_done => {
                op.sync_done = true;
                op.phase = if op.async_done { Phase::Idle } else { Phase::Waiting };
                true
            }
            _ => false,
        }
    }

    /// Whether the loading message is to show now.
    pub fn loading(&mut self, seq: u32) -> bool {
        match self.operation_mut(seq) {
            Some(op) if op.phase == Phase::Waiting => {
                op.phase = Phase::Loading;
                true
            }
            _ => false,
        }
    }

    /// `_fireResult`: nothing is sent during the waits.
    pub fn fire(&self, seq: u32) -> Option<Fired> {
        let op = self.operation.as_ref().filter(|op| op.seq == seq)?;
        if matches!(op.phase, Phase::FirstWait | Phase::SecondWait) {
            return None;
        }
        Some(Fired { loading: op.phase == Phase::Loading, complete: op.phase == Phase::Idle })
    }

    // -- The result ------------------------------------------------------

    /// `_withResult`: whether a computed result replaces the shown one.
    pub fn replaces(&mut self, complete: bool, parts: &[u32], insist: bool) -> bool {
        if let Some(shown) = &mut self.shown {
            // The same parts again do not draw again.
            if complete
                && parts.len() == shown.parts.len()
                && parts.iter().zip(&shown.parts).all(|(a, b)| *a == b.0)
            {
                shown.complete = true;
                return false;
            }
            if shown.complete {
                return complete && !(parts.is_empty() && insist);
            }
        }
        true
    }

    /// A result is shown. A result without parts is none.
    pub fn set_shown(&mut self, mut shown: Option<Shown>) {
        self.closest = None;
        // Where the mouse was, once noted, holds for the same anchor.
        if let (Some(new), Some(old)) = (&mut shown, &self.shown) {
            if new.anchor.mouse.is_none() && new.anchor.range == old.anchor.range {
                new.anchor.mouse = old.anchor.mouse;
            }
        }
        self.shown = shown.filter(|s| !s.parts.is_empty());
        if self.shown.is_none() {
            self.focused = false;
            self.focused_part = -1;
            self.placement = None;
        }
    }

    /// The shown result's parts changed in place.
    pub fn set_parts(&mut self, parts: Vec<(u32, Span)>) {
        if let Some(shown) = &mut self.shown {
            shown.parts = parts;
        }
    }

    // -- Keys ------------------------------------------------------------

    /// A key on the focused widget: what it does, and whether the key is
    /// used up.
    #[allow(clippy::too_many_arguments)]
    pub fn widget_key(
        &mut self,
        key: &str,
        code: &str,
        modifier: bool,
        alt: bool,
        shift: bool,
    ) -> (&'static str, bool) {
        let modifier_key = matches!(key, "Control" | "Meta" | "Shift" | "Alt");
        if self.chord {
            if modifier_key {
                return ("", false);
            }
            self.chord = false;
            return if modifier && code == "KeyI" { ("showOrFocus", true) } else { ("", false) };
        }
        if modifier && !shift && !alt && code == "KeyK" {
            self.chord = true;
            return ("", true);
        }
        let action = match key {
            "Escape" => "close",
            "ArrowUp" if alt => "pageUp",
            "ArrowUp" if modifier => "top",
            "ArrowUp" => "up",
            "ArrowDown" if alt => "pageDown",
            "ArrowDown" if modifier => "bottom",
            "ArrowDown" => "down",
            "ArrowLeft" => "left",
            "ArrowRight" => "right",
            "PageUp" => "pageUp",
            "PageDown" => "pageDown",
            "Home" => "top",
            "End" => "bottom",
            // The focus moves through the parts.
            "Tab" => return ("", false),
            _ => {
                if (modifier && matches!(key.to_lowercase().as_str(), "c" | "a")) || modifier_key {
                    return ("", false);
                }
                // Another key hides the hover, as the editor's own keys do.
                return ("dismiss", false);
            }
        };
        (action, true)
    }

    // -- The marker's quick fixes ----------------------------------------

    /// The status text before the quick fix lookup ends: `None` when the
    /// marker is known to have no fixes.
    pub fn lookup_needed(&self, marker: &str) -> bool {
        !matches!(&self.recent_marker, Some((key, false)) if key == marker)
    }

    pub fn looked_up(&mut self, marker: &str, has_fixes: bool) {
        self.recent_marker = Some((marker.to_string(), has_fixes));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor(line: i64, from: i64, to: i64) -> Anchor {
        Anchor { range: (line, from, line, to), inlay: None, mouse: None }
    }

    fn shown(session: &mut Session, line: i64, parts: &[(u32, Span)]) {
        session.set_shown(Some(Shown {
            anchor: anchor(line, 3, 3),
            show_line: line,
            parts: parts.to_vec(),
            ..Shown::default()
        }));
    }

    #[test]
    fn a_result_is_sent_only_after_the_waits_and_completes_with_the_last_participant() {
        let mut session = Session::new();
        let start = session.start(&anchor(1, 1, 1), 0, 0, 300).expect("a new computation");
        assert_eq!((start.first_wait, start.loading_after), (Some(150), Some(900)));
        assert!(session.start(&anchor(1, 1, 1), 0, 0, 300).is_none());
        assert_eq!(session.trigger_async(start.seq, 300), Some(150));
        session.expect(start.seq, 2);
        assert!(session.fire(start.seq).is_none());
        assert!(session.trigger_sync(start.seq));
        assert!(session.fire(start.seq).is_some_and(|f| !f.complete && !f.loading));
        assert!(session.loading(start.seq));
        assert!(session.fire(start.seq).is_some_and(|f| f.loading));
        assert!(!session.participant_done(start.seq));
        assert!(session.participant_done(start.seq));
        assert!(session.fire(start.seq).is_some_and(|f| f.complete));
        session.cancel();
        assert!(session.fire(start.seq).is_none());
    }

    #[test]
    fn moving_along_a_line_keeps_the_parts_that_still_cover_the_mouse() {
        let mut session = Session::new();
        shown(&mut session, 2, &[(1, (2, 1, 2, 6)), (2, (2, 3, 2, 3))]);
        let same = session.show(Some(&anchor(2, 3, 3)), None, (0.0, 0.0), true);
        assert_eq!(same, Showing { shows: true, ..Showing::default() });
        let along = session.show(Some(&anchor(2, 4, 4)), None, (0.0, 0.0), true);
        assert_eq!((along.keep, along.start, along.clear), (Some(vec![1]), Some(false), false));
        let away = session.show(Some(&anchor(5, 1, 1)), None, (0.0, 0.0), true);
        assert!(away.clear && away.start == Some(false));
    }

    #[test]
    fn a_partial_result_replaces_only_a_partial_one() {
        let mut session = Session::new();
        assert!(session.replaces(false, &[1], false));
        shown(&mut session, 1, &[(1, (1, 1, 1, 2))]);
        assert!(session.replaces(false, &[2], false));
        assert!(!session.replaces(true, &[1], false));
        assert!(!session.replaces(false, &[2], false));
        assert!(!session.replaces(true, &[], true));
        assert!(session.replaces(true, &[], false));
    }

    #[test]
    fn the_show_hover_chord_works_on_the_focused_widget() {
        let mut session = Session::new();
        assert_eq!(session.widget_key("k", "KeyK", true, false, false), ("", true));
        assert_eq!(session.widget_key("Control", "ControlLeft", true, false, false), ("", false));
        assert_eq!(session.widget_key("i", "KeyI", true, false, false), ("showOrFocus", true));
        assert_eq!(session.widget_key("ArrowUp", "ArrowUp", false, true, false), ("pageUp", true));
        assert_eq!(session.widget_key("x", "KeyX", false, false, false), ("dismiss", false));
        assert_eq!(session.widget_key("c", "KeyC", true, false, false), ("", false));
    }

    #[test]
    fn a_marker_without_fixes_is_not_asked_again() {
        let mut session = Session::new();
        assert!(session.lookup_needed("m"));
        session.looked_up("m", false);
        assert!(!session.lookup_needed("m"));
        assert!(session.lookup_needed("n"));
    }
}
