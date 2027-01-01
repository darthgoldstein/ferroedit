//! Soft wrapping for the view: the column a line wraps at and where it
//! breaks. Both are approximations of Monaco's line breaks computer, a
//! gap the port plan records.

/// What the wrapping column depends on.
#[derive(Debug, Clone, Copy)]
pub struct Wrapping<'a> {
    /// `wordWrap`: `off`, `on`, `wordWrapColumn` or `bounded`.
    pub mode: &'a str,
    pub column: f64,
    pub font_size: f64,
    pub viewport_width: f64,
}

/// The most UTF-16 units a view line holds, or 0 without wrapping.
pub fn budget(wrapping: Wrapping<'_>) -> usize {
    if wrapping.mode.is_empty() || wrapping.mode == "off" {
        return 0;
    }
    let char_width = wrapping.font_size * 0.602;
    // Monaco's wrapping column: the viewport's less one for the wrap
    // indicator, after the scrollbar and 2px.
    let viewport = (((wrapping.viewport_width - 14.0 - 2.0) / char_width).floor() - 1.0).max(1.0);
    let column = match wrapping.mode {
        "wordWrapColumn" => wrapping.column,
        "bounded" => wrapping.column.min(viewport),
        _ => viewport,
    };
    column.max(1.0) as usize
}

const BREAK_AFTER: &[u8] = b" \t,.;:!?)]}/\\-";

/// Where each view line after the first starts: after the last break
/// character that fits, or at the budget.
pub fn breaks(text: &[u16], budget: usize) -> Vec<usize> {
    let mut breaks = Vec::new();
    if budget == 0 {
        return breaks;
    }
    let mut start = 0;
    while text.len() - start > budget {
        let hard = start + budget;
        let at = (start + 2..=hard)
            .rev()
            .find(|&i| u8::try_from(text[i - 1]).is_ok_and(|unit| BREAK_AFTER.contains(&unit)))
            .unwrap_or(hard);
        breaks.push(at);
        start = at;
    }
    breaks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn budgets_and_breaks() {
        let wrapping = Wrapping {
            mode: "on",
            column: 80.0,
            font_size: 14.0,
            viewport_width: 600.0,
        };
        assert_eq!(budget(wrapping), 68);
        assert_eq!(budget(Wrapping { mode: "off", ..wrapping }), 0);
        assert_eq!(budget(Wrapping { mode: "bounded", column: 40.0, ..wrapping }), 40);
        assert_eq!(budget(Wrapping { mode: "wordWrapColumn", ..wrapping }), 80);
        assert_eq!(breaks(&units("ab cd efgh"), 4), [3, 6]);
        assert_eq!(breaks(&units("abcdefgh"), 3), [3, 6]);
        assert!(breaks(&units("abc"), 3).is_empty());
    }
}
