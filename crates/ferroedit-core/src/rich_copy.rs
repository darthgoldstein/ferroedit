//! The HTML a copy puts on the clipboard beside the text: `getRichTextToCopy` of `viewModelImpl.js`
//! and `tokenizeLineToHTML` of `textToHtmlTokenizer.js`.

use crate::line_tokens::LineTokens;
use crate::token_theme::{metadata_font_style, metadata_foreground, Color};

/// The font the copied block is styled with.
pub struct CopyFont<'a> {
    pub family: &'a str,
    /// The platform's default family, which the editor's own options start from.
    pub default_family: &'a str,
    pub weight: &'a str,
    pub size: f64,
    pub line_height: f64,
}

/// `Color.Format.CSS.formatHex`.
fn hex(color: Option<&Color>) -> String {
    color.map_or_else(
        || "#000000".to_string(),
        |c| format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b),
    )
}

/// The family list: the editor's family first, then the platform's default.
fn family_list(font: &CopyFont) -> String {
    let bad = font.family.contains([':', ';', '\\', '/', '<', '>']);
    if bad || font.family == font.default_family {
        return font.default_family.to_string();
    }
    let mut family = font.family.replace('"', "'");
    if !family.contains([',', '\'']) && family.contains(['+', ' ']) {
        family = format!("'{family}'");
    }
    format!("{family}, {}", font.default_family)
}

/// The opening tag of the block around the lines.
pub fn open_tag(font: &CopyFont, color_map: &[Option<Color>]) -> String {
    let color = |id: usize| hex(color_map.get(id).and_then(Option::as_ref));
    format!(
        "<div style=\"color: {};background-color: {};font-family: {};font-weight: {};font-size: {}px;line-height: {}px;white-space: pre;\">",
        color(1),
        color(2),
        family_list(font),
        font.weight,
        font.size,
        font.line_height,
    )
}

fn is_full_width(c: u16) -> bool {
    matches!(c, 0x2e80..=0xd7af | 0xf900..=0xfaff | 0xff01..=0xff5e)
}

/// `TokenMetadata.getInlineStyleFromMetadata`, with the colour as hex.
fn inline_style(metadata: u32, color_map: &[Option<Color>]) -> String {
    let foreground = metadata_foreground(metadata) as usize;
    let color = hex(color_map.get(foreground).and_then(Option::as_ref));
    let mut style = format!("color: {color};");
    let font_style = metadata_font_style(metadata);
    if font_style & 1 != 0 {
        style.push_str("font-style: italic;");
    }
    if font_style & 2 != 0 {
        style.push_str("font-weight: bold;");
    }
    let mut decoration = String::new();
    if font_style & 4 != 0 {
        decoration.push_str(" underline");
    }
    if font_style & 8 != 0 {
        decoration.push_str(" line-through");
    }
    if !decoration.is_empty() {
        style.push_str(&format!("text-decoration:{decoration};"));
    }
    style
}

/// Appends `tokenizeLineToHTML` of `line` between the offsets `start` and `end`. An empty line is a
/// break, as the caller of Monaco's function writes it.
#[allow(clippy::too_many_arguments)]
pub fn push_line(
    out: &mut Vec<u16>,
    line: &[u16],
    tokens: &LineTokens,
    color_map: &[Option<Color>],
    start: usize,
    end: usize,
    tab_size: usize,
    use_nbsp: bool,
) {
    let push = |out: &mut Vec<u16>, text: &str| out.extend(text.encode_utf16());
    if line.is_empty() {
        push(out, "<br>");
        return;
    }
    let tab_size = tab_size.max(1);
    push(out, "<div>");
    let mut index = 0;
    let mut width = 0;
    let mut previous_is_space = true;
    for token in 0..tokens.count() {
        let token_end = tokens.end_offset(token);
        let mut content = Vec::new();
        while index < token_end.min(line.len()) && index < end {
            let c = line[index];
            index += 1;
            let tab = c == 9;
            width += if is_full_width(c) {
                2
            } else {
                usize::from(!tab)
            };
            if index <= start {
                if tab {
                    width += tab_size - width % tab_size;
                }
                continue;
            }
            match c {
                9 | 32 => {
                    let spaces = if tab { tab_size - width % tab_size } else { 1 };
                    if tab {
                        width += spaces;
                    }
                    for _ in 0..spaces {
                        if use_nbsp && previous_is_space {
                            push(&mut content, "&#160;");
                            previous_is_space = false;
                        } else {
                            content.push(32);
                            previous_is_space = true;
                        }
                    }
                }
                _ => {
                    match c {
                        60 => push(&mut content, "&lt;"),
                        62 => push(&mut content, "&gt;"),
                        38 => push(&mut content, "&amp;"),
                        0 => push(&mut content, "&#00;"),
                        0xfeff | 0x2028 | 0x2029 | 0x85 => content.push(0xfffd),
                        // A zero width space: a carriage return would break the line.
                        13 => push(&mut content, "&#8203"),
                        _ => content.push(c),
                    }
                    previous_is_space = false;
                }
            }
        }
        if token_end <= start {
            continue;
        }
        push(out, "<span style=\"");
        push(out, &inline_style(tokens.metadata(token), color_map));
        push(out, "\">");
        out.extend(content);
        push(out, "</span>");
        if token_end > end || index >= end || start >= end {
            break;
        }
    }
    push(out, "</div>");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font(family: &str) -> CopyFont<'_> {
        CopyFont {
            family,
            default_family: "'Droid Sans Mono', monospace",
            weight: "normal",
            size: 14.0,
            line_height: 19.0,
        }
    }

    #[test]
    fn family_names_are_quoted_and_followed_by_the_default() {
        assert_eq!(
            family_list(&font("Fira Code")),
            "'Fira Code', 'Droid Sans Mono', monospace"
        );
        assert_eq!(family_list(&font("a;b")), "'Droid Sans Mono', monospace");
    }
}
