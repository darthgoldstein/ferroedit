//! The color picker's model (`colorPickerModel.js`) and the decisions
//! of `hoverColorPickerContribution.js`. The providers, their
//! presentations and the edits stay with the caller.

use crate::color_picker::{guess_presentation, Color, Hsva, Rgba};

/// One picker over one color.
#[derive(Debug)]
pub struct ColorSession {
    original: Color,
    color: Color,
    /// The color of the last flush, which is what Insert takes.
    flushed: Color,
    labels: Vec<String>,
    index: usize,
}

impl ColorSession {
    /// From a provider's color, whose channels run from 0 to 1.
    pub fn new(red: f64, green: f64, blue: f64, alpha: f64) -> ColorSession {
        let channel = |v: f64| (v * 255.0 + 0.5).floor();
        let color = Color::from_rgba(Rgba::new(channel(red), channel(green), channel(blue), alpha));
        ColorSession {
            original: color,
            color,
            flushed: color,
            labels: Vec::new(),
            index: 0,
        }
    }

    /// The color as a provider takes it: `[red, green, blue, alpha]`.
    pub fn provider_color(&self) -> [f64; 4] {
        let rgba = self.color.rgba;
        [
            f64::from(rgba.r) / 255.0,
            f64::from(rgba.g) / 255.0,
            f64::from(rgba.b) / 255.0,
            rgba.a,
        ]
    }

    /// The labels the provider answered with; an index past them goes
    /// back to the first.
    pub fn set_presentations(&mut self, labels: Vec<String>) {
        self.labels = labels;
        if self.index >= self.labels.len() {
            self.index = 0;
        }
    }

    /// Selects the presentation the original text was written in.
    pub fn guess(&mut self, original_text: &str) {
        if let Ok(index) = usize::try_from(guess_presentation(&self.labels, original_text)) {
            self.index = index;
        }
    }

    pub fn next_presentation(&mut self) {
        self.index = match self.labels.len() {
            0 => 0,
            count => (self.index + 1) % count,
        };
    }

    pub fn index(&self) -> usize {
        self.index
    }

    /// A change from the picker: `saturation` takes saturation and
    /// value, `opacity` and `hue` a fraction, `original` nothing.
    /// Whether the color changed.
    pub fn pick(&mut self, action: &str, x: f64, y: f64) -> bool {
        let hsva = self.color.hsva();
        let color = match action {
            "saturation" => Color::from_hsva(Hsva::new(f64::from(hsva.h), x, y, hsva.a)),
            "opacity" => Color::from_hsva(Hsva::new(f64::from(hsva.h), hsva.s, hsva.v, x)),
            "hue" => {
                let h = (1.0 - x) * 360.0;
                let h = if h == 360.0 { 0.0 } else { h };
                Color::from_hsva(Hsva::new(h, hsva.s, hsva.v, hsva.a))
            }
            "original" => self.original,
            _ => return false,
        };
        if self.color.equals(&color) {
            return false;
        }
        self.color = color;
        true
    }

    pub fn flush(&mut self) {
        self.flushed = self.color;
    }

    pub fn revert_to_flushed(&mut self) {
        self.color = self.flushed;
    }

    pub fn label(&self) -> &str {
        self.labels.get(self.index).map_or("", String::as_str)
    }

    pub fn picked(&self) -> &Color {
        &self.color
    }

    pub fn original(&self) -> &Color {
        &self.original
    }

    /// Whether the header is to use dark text: by the color, or by the
    /// hover's background when the color is mostly see-through.
    pub fn light(&self, background: Option<&str>) -> bool {
        if self.color.rgba.a >= 0.5 {
            return self.color.is_lighter();
        }
        let Some(hex) = background.and_then(|b| b.get(..7)) else {
            return false;
        };
        hex.starts_with('#')
            && hex[1..].bytes().all(|b| b.is_ascii_hexdigit())
            && crate::color_picker::parse_hex(hex).is_some_and(|c| c.is_lighter())
    }
}

/// Whether `colorDecoratorsActivatedOn` lets a hover from `source`
/// (0 the mouse, 1 a click, else the keyboard) show the picker.
pub fn hover_wanted(activated_on: &str, source: u8) -> bool {
    match source {
        0 => activated_on == "hover" || activated_on == "clickAndHover",
        1 => activated_on == "click" || activated_on == "clickAndHover",
        _ => true,
    }
}

/// Whether the anchor on `line` hits the color at `range`; a click's
/// anchor is shifted one column past the swatch.
pub fn anchor_hits(
    range: [i64; 4],
    line: i64,
    anchor_start: i64,
    anchor_end: i64,
    source: u8,
) -> bool {
    let [start_line, start_column, _, end_column] = range;
    let contained = start_line == line && start_column <= anchor_start && end_column >= anchor_end;
    contained || (source == 1 && start_column + 1 == anchor_start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_and_presentations() {
        let mut session = ColorSession::new(1.0, 0.0, 0.0, 1.0);
        session.set_presentations(vec!["rgb(255, 0, 0)".into(), "#ff0000".into()]);
        session.guess("#FF0000");
        assert_eq!((session.index(), session.label()), (1, "#ff0000"));
        session.next_presentation();
        assert_eq!(session.index(), 0);
        assert!(!session.pick("saturation", 1.0, 1.0));
        assert!(session.pick("hue", 2.0 / 3.0, 0.0));
        assert_eq!(session.provider_color(), [0.0, 1.0, 0.0, 1.0]);
        session.flush();
        assert!(session.pick("original", 0.0, 0.0));
        session.revert_to_flushed();
        assert_eq!(session.picked().format_css(), "#00ff00");
        assert!(session.pick("opacity", 0.25, 0.0));
        assert!(session.light(Some("#ffffff")));
        assert!(!session.light(Some("rgb(255")));
        session.set_presentations(Vec::new());
        assert_eq!(session.label(), "");
        assert!(anchor_hits([2, 4, 2, 11], 2, 5, 6, 0));
        assert!(!anchor_hits([2, 4, 2, 11], 2, 12, 13, 1));
        assert!(hover_wanted("clickAndHover", 1) && !hover_wanted("hover", 1));
    }
}
