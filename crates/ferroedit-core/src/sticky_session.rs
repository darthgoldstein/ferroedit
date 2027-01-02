//! Sticky scroll around `contrib2::sticky_state`: which model the
//! lines come from, what each sticky line shows beside its text, and
//! where the focus commands go.

use serde_json::{json, Value};

use crate::contrib2::{sticky_outline_root, sticky_state, sticky_state_from, StickyElement};

/// The indentation regions, kept until their key changes: they depend
/// only on the text, language, tab size and region limit, not on the
/// scroll position.
#[derive(Debug, Default)]
pub struct IndentRegions {
    key: Option<String>,
    regions: Vec<(i64, i64)>,
}

impl IndentRegions {
    pub fn get(&mut self, key: &str, compute: impl FnOnce() -> Vec<(i64, i64)>) -> &[(i64, i64)] {
        if self.key.as_deref() != Some(key) {
            self.key = Some(key.to_string());
            self.regions = compute();
        }
        &self.regions
    }
}

fn with(base: &Value, model: &str, regions: &[(i64, i64)]) -> Value {
    let mut input = base.clone();
    if let Some(map) = input.as_object_mut() {
        map.insert("model".into(), json!(model));
        map.insert("regions".into(), json!(regions));
    }
    sticky_state(&input)
}

/// A provider's outline as the sticky lines read it, built when the
/// symbols arrive and kept, so a scroll or a keystroke does not build it
/// again.
#[derive(Debug)]
pub struct StickyOutline(StickyElement);

impl StickyOutline {
    /// From `[providerId, symbols]` rows; `None` when no provider gave
    /// symbols.
    pub fn new(symbol_groups: Value) -> Option<Self> {
        sticky_outline_root(&json!({ "symbolGroups": symbol_groups })).map(Self)
    }
}

/// The sticky state from the first model that applies, starting at
/// `default_model`: the outline (when a provider gave symbols), the
/// folding providers' regions (when one answered), then the indentation.
/// `base` is `sticky_state`'s input without the model.
pub fn model_state(
    base: &Value,
    default_model: &str,
    outline: Option<&StickyOutline>,
    folding: impl FnOnce() -> Option<Vec<(i64, i64)>>,
    indentation: impl FnOnce() -> Vec<(i64, i64)>,
) -> Value {
    if default_model == "outlineModel" {
        if let Some(outline) = outline {
            return sticky_state_from(base, &outline.0);
        }
    }
    if default_model != "indentationModel" {
        // Providers that answer with no ranges still make the model.
        if let Some(regions) = folding() {
            return with(base, "foldingProviderModel", &regions);
        }
    }
    let regions = indentation();
    if regions.is_empty() {
        return json!({
            "startLineNumbers": [], "endLineNumbers": [], "lastLineRelativePosition": 0,
        });
    }
    with(base, "indentationModel", &regions)
}

/// A sticky line's margin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Margin {
    pub line: i64,
    pub label: String,
    /// The folding icon: whether the region is collapsed.
    pub folding: Option<bool>,
    pub folding_visible: bool,
}

/// The editor options a sticky line's margin follows.
#[derive(Debug, Clone, Copy)]
pub struct MarginOptions<'a> {
    /// `lineNumbers`: `on`, `off`, `relative` or `interval`.
    pub line_numbers: &'a str,
    pub cursor_line: i64,
    pub folding: bool,
    pub show_folding_controls: &'a str,
}

/// The sticky line at `index`, showing `line`; `region` is whether a
/// folding region starts there and is collapsed.
pub fn margin(
    line: i64,
    index: i64,
    region: Option<bool>,
    hover_index: i64,
    options: MarginOptions<'_>,
) -> Margin {
    let label = match options.line_numbers {
        "off" => String::new(),
        "relative" => (line - options.cursor_line).abs().to_string(),
        "interval" if line % 10 != 0 => String::new(),
        _ => line.to_string(),
    };
    let folding = region.filter(|_| options.folding && options.show_folding_controls != "never");
    let folding_visible = folding.is_some_and(|collapsed| {
        collapsed || options.show_folding_controls == "always" || hover_index == index
    });
    Margin { line, label, folding, folding_visible }
}

/// The line `selectNext`/`selectPrevious`/`focusStickyScroll` focuses
/// (`id` without its `editor.action.`), given the focused one (-1 for
/// none).
pub fn focus_target(id: &str, focused: i64, count: i64) -> Option<i64> {
    match id {
        "focusStickyScroll" => (count > 0).then(|| count - 1),
        "selectNextStickyScrollLine" => {
            (focused >= 0 && focused < count - 1).then(|| focused + 1)
        }
        "selectPreviousStickyScrollLine" => (focused > 0).then(|| focused - 1),
        _ => None,
    }
}

/// Where a click on the folding icon of sticky line `index` leaves the
/// scroll, so that the line stays put.
pub fn fold_scroll_top(scroll_top: f64, index: i64, line_height: f64, was_collapsed: bool) -> f64 {
    let lines = (index + 1) as f64 * line_height;
    if was_collapsed {
        scroll_top + lines
    } else {
        (scroll_top - lines).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn margins_and_commands() {
        let options = MarginOptions {
            line_numbers: "relative",
            cursor_line: 10,
            folding: true,
            show_folding_controls: "mouseover",
        };
        let one = margin(4, 1, Some(false), 1, options);
        assert_eq!((one.label.as_str(), one.folding, one.folding_visible), ("6", Some(false), true));
        assert!(!margin(4, 0, Some(false), 1, options).folding_visible);
        assert!(margin(4, 0, Some(true), -1, options).folding_visible);
        let interval = MarginOptions { line_numbers: "interval", folding: false, ..options };
        assert_eq!(margin(4, 0, Some(true), 0, interval).label, "");
        assert_eq!(margin(20, 0, Some(true), 0, interval).folding, None);
        assert_eq!(focus_target("focusStickyScroll", -1, 3), Some(2));
        assert_eq!(focus_target("selectNextStickyScrollLine", 2, 3), None);
        assert_eq!(focus_target("selectPreviousStickyScrollLine", 2, 3), Some(1));
        assert_eq!(fold_scroll_top(10.0, 1, 18.0, false), 0.0);
        assert_eq!(fold_scroll_top(10.0, 1, 18.0, true), 46.0);
    }

    #[test]
    fn indentation_is_computed_once_per_key() {
        let mut cache = IndentRegions::default();
        assert_eq!(cache.get("a", || vec![(1, 2)]), [(1, 2)]);
        assert_eq!(cache.get("a", || vec![(3, 4)]), [(1, 2)]);
        assert_eq!(cache.get("b", || vec![(3, 4)]), [(3, 4)]);
    }
}
