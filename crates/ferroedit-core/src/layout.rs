//! Monaco's `EditorLayoutInfoComputer`: where the margins, the content,
//! the minimap and the scrollbars go, and the wrapping column.

use serde::Deserialize;
use serde_json::{json, Value};

/// The `minimap` option with its defaults.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MinimapOptions {
    pub enabled: bool,
    pub side: String,
    pub size: String,
    pub show_slider: String,
    pub render_characters: bool,
    pub max_column: f64,
    pub scale: f64,
}

impl Default for MinimapOptions {
    fn default() -> Self {
        MinimapOptions {
            enabled: true,
            side: "right".into(),
            size: "proportional".into(),
            show_slider: "mouseover".into(),
            render_characters: true,
            max_column: 120.0,
            scale: 1.0,
        }
    }
}

/// What the layout is computed from. Sizes are CSS pixels.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Input {
    pub outer_width: f64,
    pub outer_height: f64,
    pub line_height: f64,
    pub typical_halfwidth_character_width: f64,
    pub max_digit_width: f64,
    pub pixel_ratio: f64,
    pub view_line_count: f64,
    pub line_numbers_digit_count: f64,
    pub glyph_margin_decoration_lane_count: f64,
    /// `wordWrap`.
    pub word_wrap: String,
    pub word_wrap_column: f64,
    /// `wordWrapIndicator` is not `off`.
    pub wrap_indicator: bool,
    /// Accessibility support is on and long lines dominate the model.
    pub word_wrap_minified: bool,
    pub glyph_margin: bool,
    pub line_numbers: bool,
    pub line_numbers_min_chars: f64,
    pub scroll_beyond_last_line: bool,
    pub padding_top: f64,
    pub padding_bottom: f64,
    pub minimap: MinimapOptions,
    pub vertical_scrollbar_size: f64,
    pub horizontal_scrollbar_size: f64,
    pub vertical_has_arrows: bool,
    pub arrow_size: f64,
    pub line_decorations_width: f64,
    /// Folding controls take room beside the line numbers.
    pub folding_controls: bool,
}

/// The minimap's last "fit" layout, kept so that wrapping does not
/// flicker between two widths.
#[derive(Debug, Default)]
pub struct Memory {
    stable: Option<Stable>,
    fit_remaining_width: f64,
    fit_max_scale: f64,
}

#[derive(Debug, PartialEq)]
struct Stable {
    outer_height: f64,
    line_height: f64,
    character_width: f64,
    pixel_ratio: f64,
    scroll_beyond_last_line: bool,
    padding_top: f64,
    padding_bottom: f64,
    minimap: MinimapOptions,
    vertical_scrollbar_width: f64,
    is_viewport_wrapping: bool,
}

/// JavaScript's `Math.round`.
fn round(x: f64) -> f64 {
    (x + 0.5).floor()
}

struct Minimap {
    render: u8,
    left: f64,
    width: f64,
    height_is_editor_height: bool,
    is_sampling: bool,
    scale: f64,
    line_height: f64,
    inner_width: f64,
    inner_height: f64,
    outer_width: f64,
    outer_height: f64,
}

impl Minimap {
    fn json(&self) -> Value {
        json!({
            "renderMinimap": self.render,
            "minimapLeft": number(self.left),
            "minimapWidth": number(self.width),
            "minimapHeightIsEditorHeight": self.height_is_editor_height,
            "minimapIsSampling": self.is_sampling,
            "minimapScale": number(self.scale),
            "minimapLineHeight": number(self.line_height),
            "minimapCanvasInnerWidth": number(self.inner_width),
            "minimapCanvasInnerHeight": number(self.inner_height),
            "minimapCanvasOuterWidth": number(self.outer_width),
            "minimapCanvasOuterHeight": number(self.outer_height),
        })
    }
}

/// A whole number as an integer, so it reads as JavaScript writes it.
fn number(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 9e15 {
        json!(x as i64)
    } else {
        json!(x)
    }
}

/// `_computeMinimapLayout`.
fn minimap(
    input: &Input,
    remaining_width: f64,
    is_viewport_wrapping: bool,
    memory: &mut Memory,
) -> Minimap {
    let options = &input.minimap;
    let pixel_ratio = input.pixel_ratio;
    let outer_height = input.outer_height;
    if !options.enabled {
        return Minimap {
            render: 0,
            left: 0.0,
            width: 0.0,
            height_is_editor_height: false,
            is_sampling: false,
            scale: 1.0,
            line_height: 1.0,
            inner_width: 0.0,
            inner_height: (pixel_ratio * outer_height).floor(),
            outer_width: 0.0,
            outer_height,
        };
    }
    let stable = Stable {
        outer_height,
        line_height: input.line_height,
        character_width: input.typical_halfwidth_character_width,
        pixel_ratio,
        scroll_beyond_last_line: input.scroll_beyond_last_line,
        padding_top: input.padding_top,
        padding_bottom: input.padding_bottom,
        minimap: options.clone(),
        vertical_scrollbar_width: input.vertical_scrollbar_size,
        is_viewport_wrapping,
    };
    let could_use_memory = memory.stable.as_ref() == Some(&stable);
    let line_height = input.line_height;
    let character_width = input.typical_halfwidth_character_width;
    let mut scale = if pixel_ratio >= 2.0 {
        round(options.scale * 2.0)
    } else {
        options.scale.max((options.scale * pixel_ratio + 0.125).floor())
    };
    let scrollbar_width = input.vertical_scrollbar_size;
    let view_lines = input.view_line_count;
    let base_char_height = if options.render_characters { 2.0 } else { 3.0 };
    let mut inner_height = (pixel_ratio * outer_height).floor();
    let canvas_outer_height = inner_height / pixel_ratio;
    let mut height_is_editor_height = false;
    let mut is_sampling = false;
    let mut minimap_line_height = base_char_height * scale;
    let mut char_width = scale / pixel_ratio;
    let mut width_multiplier: f64 = 1.0;
    if options.size == "fill" || options.size == "fit" {
        let viewport_lines = outer_height / line_height;
        let before_first = (input.padding_top / line_height).floor();
        let mut beyond_last = (input.padding_bottom / line_height).floor();
        if input.scroll_beyond_last_line {
            beyond_last = beyond_last.max(viewport_lines - 1.0);
        }
        let desired_ratio =
            (before_first + view_lines + beyond_last) / (pixel_ratio * outer_height);
        let minimap_lines = (view_lines / desired_ratio).floor();
        if view_lines / minimap_lines > 1.0 {
            height_is_editor_height = true;
            is_sampling = true;
            scale = 1.0;
            minimap_line_height = 1.0;
            char_width = scale / pixel_ratio;
        } else {
            let mut fit_becomes_fill = false;
            let mut max_scale = scale + 1.0;
            let remembered = is_viewport_wrapping
                && could_use_memory
                && remaining_width <= memory.fit_remaining_width;
            if options.size == "fit" {
                let effective =
                    ((before_first + view_lines + beyond_last) * minimap_line_height).ceil();
                if remembered {
                    fit_becomes_fill = true;
                    max_scale = memory.fit_max_scale;
                } else {
                    fit_becomes_fill = effective > inner_height;
                }
            }
            if options.size == "fill" || fit_becomes_fill {
                height_is_editor_height = true;
                let configured = scale;
                minimap_line_height =
                    (line_height * pixel_ratio).min((1.0 / desired_ratio).floor().max(1.0));
                if remembered {
                    max_scale = memory.fit_max_scale;
                }
                scale = max_scale.min((minimap_line_height / base_char_height).floor().max(1.0));
                if scale > configured {
                    width_multiplier = (scale / configured).min(2.0);
                }
                char_width = scale / pixel_ratio / width_multiplier;
                inner_height = (viewport_lines.max(before_first + view_lines + beyond_last)
                    * minimap_line_height)
                    .ceil();
                if is_viewport_wrapping {
                    memory.stable = Some(stable);
                    memory.fit_remaining_width = remaining_width;
                    memory.fit_max_scale = scale;
                } else {
                    memory.stable = None;
                    memory.fit_remaining_width = 0.0;
                }
            }
        }
    }
    let max_width = (options.max_column * char_width).floor();
    let width = max_width.min(
        (((remaining_width - scrollbar_width - 2.0) * char_width)
            / (character_width + char_width))
            .floor()
            .max(0.0)
            + 8.0,
    );
    let inner_width = (pixel_ratio * width).floor();
    Minimap {
        render: if options.render_characters { 1 } else { 2 },
        left: if options.side == "left" {
            0.0
        } else {
            input.outer_width - width - scrollbar_width
        },
        width,
        height_is_editor_height,
        is_sampling,
        scale,
        line_height: minimap_line_height,
        inner_width: (inner_width * width_multiplier).floor(),
        inner_height,
        outer_width: inner_width / pixel_ratio,
        outer_height: canvas_outer_height,
    }
}

/// The editor's `EditorLayoutInfo`.
pub fn compute(input: &Input, memory: &mut Memory) -> Value {
    let mut decorations_width = input.line_decorations_width;
    if input.folding_controls {
        decorations_width += 16.0;
    }
    let line_numbers_width = if input.line_numbers {
        round(input.line_numbers_digit_count.max(input.line_numbers_min_chars)
            * input.max_digit_width)
    } else {
        0.0
    };
    let glyph_width = if input.glyph_margin {
        input.line_height * input.glyph_margin_decoration_lane_count
    } else {
        0.0
    };
    let mut glyph_left = 0.0;
    let mut line_numbers_left = glyph_left + glyph_width;
    let mut decorations_left = line_numbers_left + line_numbers_width;
    let mut content_left = decorations_left + decorations_width;
    let remaining = input.outer_width - glyph_width - line_numbers_width - decorations_width;
    let mut viewport_wrapping = false;
    let mut wrapping_column = -1.0;
    if input.word_wrap_minified || input.word_wrap == "on" || input.word_wrap == "bounded" {
        viewport_wrapping = true;
    } else if input.word_wrap == "wordWrapColumn" {
        wrapping_column = input.word_wrap_column;
    }
    let minimap = minimap(input, remaining, viewport_wrapping, memory);
    if minimap.render != 0 && minimap.left == 0.0 {
        glyph_left += minimap.width;
        line_numbers_left += minimap.width;
        decorations_left += minimap.width;
        content_left += minimap.width;
    }
    let content_width = remaining - minimap.width;
    let viewport_column = ((content_width - input.vertical_scrollbar_size - 2.0)
        / input.typical_halfwidth_character_width)
        .floor()
        .max(1.0);
    let arrow = if input.vertical_has_arrows { input.arrow_size } else { 0.0 };
    if viewport_wrapping {
        let indicator = if input.wrap_indicator { 1.0 } else { 0.0 };
        wrapping_column = (viewport_column - indicator).max(1.0);
        if input.word_wrap == "bounded" {
            wrapping_column = wrapping_column.min(input.word_wrap_column);
        }
    }
    json!({
        "width": number(input.outer_width),
        "height": number(input.outer_height),
        "glyphMarginLeft": number(glyph_left),
        "glyphMarginWidth": number(glyph_width),
        "glyphMarginDecorationLaneCount": number(input.glyph_margin_decoration_lane_count),
        "lineNumbersLeft": number(line_numbers_left),
        "lineNumbersWidth": number(line_numbers_width),
        "decorationsLeft": number(decorations_left),
        "decorationsWidth": number(decorations_width),
        "contentLeft": number(content_left),
        "contentWidth": number(content_width),
        "minimap": minimap.json(),
        "viewportColumn": number(viewport_column),
        "isWordWrapMinified": input.word_wrap_minified,
        "isViewportWrapping": viewport_wrapping,
        "wrappingColumn": number(wrapping_column),
        "verticalScrollbarWidth": number(input.vertical_scrollbar_size),
        "horizontalScrollbarHeight": number(input.horizontal_scrollbar_size),
        "overviewRuler": {
            "top": number(arrow),
            "width": number(input.vertical_scrollbar_size),
            "height": number(input.outer_height - 2.0 * arrow),
            "right": 0,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_layout() {
        let input = Input {
            outer_width: 700.0,
            outer_height: 400.0,
            line_height: 19.0,
            typical_halfwidth_character_width: 7.7,
            max_digit_width: 7.7,
            pixel_ratio: 1.0,
            view_line_count: 100.0,
            line_numbers_digit_count: 3.0,
            glyph_margin_decoration_lane_count: 1.0,
            word_wrap: "on".into(),
            word_wrap_column: 80.0,
            wrap_indicator: true,
            line_numbers: true,
            line_numbers_min_chars: 5.0,
            scroll_beyond_last_line: true,
            vertical_scrollbar_size: 14.0,
            horizontal_scrollbar_size: 12.0,
            arrow_size: 11.0,
            line_decorations_width: 10.0,
            folding_controls: true,
            ..Input::default()
        };
        let info = compute(&input, &mut Memory::default());
        assert_eq!(info["lineNumbersWidth"], 39);
        assert_eq!(info["contentLeft"], 65);
        assert_eq!(info["minimap"]["minimapWidth"], 79);
        assert_eq!(info["contentWidth"], 556);
        assert_eq!(info["viewportColumn"], 70);
        assert_eq!(info["wrappingColumn"], 69);
    }
}
