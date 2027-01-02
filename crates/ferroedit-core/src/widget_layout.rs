//! Where content, overlay and glyph margin widgets go, ported from
//! Monaco 0.58.0's `viewParts/contentWidgets`, `viewParts/overlayWidgets`
//! and `viewParts/glyphMargin`.

use serde::{Deserialize, Serialize};

/// A point a content widget hangs on: `top` from the viewport's top,
/// `left` from the content's start, and the line's height.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
pub struct Anchor {
    pub top: f64,
    pub left: f64,
    pub height: f64,
}

/// Where the editor is on the page, and the page's visible size.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Page {
    /// The editor's page position and width.
    pub top: f64,
    pub left: f64,
    pub width: f64,
    pub window_width: f64,
    pub window_height: f64,
    pub scroll_x: f64,
    pub scroll_y: f64,
}

/// What a content widget's place is computed from.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ContentWidget {
    /// `ContentWidgetPositionPreference`: exact 0, above 1, below 2.
    pub preference: Vec<u8>,
    pub primary: Anchor,
    pub secondary: Option<Anchor>,
    pub width: f64,
    pub height: f64,
    /// `allowEditorOverflow`, when the `allowOverflow` option lets it.
    pub overflow: bool,
    /// The `fixedOverflowWidgets` option.
    pub fixed: bool,
    pub scroll_left: f64,
    pub content_left: f64,
    pub viewport_width: f64,
    pub viewport_height: f64,
    /// `typicalFullwidthCharacterWidth`.
    pub full_width: f64,
    pub page: Page,
}

/// The preference taken, and the coordinate: from the content's start and
/// the viewport's top, or for an overflowing widget from the editor's
/// corner (the page's, when fixed).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Placement {
    pub position: u8,
    pub top: f64,
    pub left: f64,
}

/// A box above or below the anchor.
struct Room {
    fits_above: bool,
    above: f64,
    fits_below: bool,
    below: f64,
    left: f64,
}

impl ContentWidget {
    /// `_reduceAnchorCoordinates`: lean to the secondary anchor while
    /// still touching the primary one.
    fn anchor(&self) -> Anchor {
        let primary = self.primary;
        let Some(secondary) = self.secondary else { return primary };
        let left = if secondary.left < primary.left {
            secondary.left.max(primary.left - self.width + self.full_width)
        } else {
            secondary.left.min(primary.left + self.width - self.full_width)
        };
        Anchor { left, ..primary }
    }

    /// `_layoutBoxInViewport`.
    fn in_viewport(&self, anchor: Anchor) -> Room {
        let under = anchor.top + anchor.height;
        let mut left = anchor.left;
        if left + self.width > self.scroll_left + self.viewport_width {
            left = self.scroll_left + self.viewport_width - self.width;
        }
        left = left.max(self.scroll_left);
        Room {
            fits_above: anchor.top >= self.height,
            above: anchor.top - self.height,
            fits_below: self.viewport_height - under >= self.height,
            below: under,
            left,
        }
    }

    /// `_layoutHorizontalSegmentInPage`: the place from the editor and
    /// from the page of a segment starting at `left`.
    fn in_page_across(&self, mut left: f64) -> (f64, f64) {
        const PADDING: f64 = 15.0;
        let page = self.page;
        let min = PADDING.max(page.left - self.width);
        let max = (page.left + page.width + self.width).min(page.window_width - PADDING);
        let mut absolute = page.left + left - page.scroll_x;
        if absolute + self.width > max {
            let delta = absolute - (max - self.width);
            absolute -= delta;
            left -= delta;
        }
        if absolute < min {
            let delta = absolute - min;
            absolute -= delta;
            left -= delta;
        }
        (left, absolute)
    }

    /// `_layoutBoxInPage`.
    fn in_page(&self, anchor: Anchor) -> Room {
        const CLEARANCE: f64 = 22.0;
        let page = self.page;
        let above = anchor.top - self.height;
        let below = anchor.top + anchor.height;
        let absolute_above = page.top + above - page.scroll_y;
        let absolute_below = page.top + below - page.scroll_y;
        let (left, absolute_left) = self.in_page_across(anchor.left - self.scroll_left + self.content_left);
        let fits_above = absolute_above >= CLEARANCE;
        let fits_below = absolute_below + self.height <= page.window_height - CLEARANCE;
        if self.fixed {
            Room {
                fits_above,
                above: absolute_above.max(CLEARANCE),
                fits_below,
                below: absolute_below,
                left: absolute_left,
            }
        } else {
            Room { fits_above, above, fits_below, below, left }
        }
    }

    /// `_prepareRenderWidget`: the first preference that fits, else the
    /// first one taken anyway.
    pub fn place(&self) -> Option<Placement> {
        let anchor = self.anchor();
        let room = if self.overflow { self.in_page(anchor) } else { self.in_viewport(anchor) };
        for pass in 1..=2 {
            for &preference in &self.preference {
                let top = match preference {
                    1 => (pass == 2 || room.fits_above).then_some(room.above),
                    2 => (pass == 2 || room.fits_below).then_some(room.below),
                    _ => {
                        let left = anchor.left + if self.overflow { self.content_left } else { 0.0 };
                        return Some(Placement { position: 0, top: anchor.top, left });
                    }
                };
                if let Some(top) = top {
                    return Some(Placement { position: preference, top, left: room.left });
                }
            }
        }
        None
    }
}

/// An overlay widget, as far as its place goes.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OverlayWidget {
    /// `OverlayWidgetPositionPreference`: top right 0, bottom right 1,
    /// top centre 2.
    pub preference: Option<u8>,
    /// A position given as coordinates instead.
    pub at: Option<[f64; 2]>,
    pub stack: Option<f64>,
    pub width: f64,
    pub height: f64,
}

/// The styles of an overlay widget; `None` leaves one unset.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct OverlayPlace {
    pub top: Option<f64>,
    pub left: Option<f64>,
    pub right: Option<String>,
}

/// `ViewOverlayWidgets.render`: the places of the widgets, which come in
/// the order they were added; stacked ones pile up by stack ordinal.
pub fn overlay_places(
    widgets: &[OverlayWidget],
    editor_height: f64,
    horizontal_scrollbar: f64,
    vertical_scrollbar_width: f64,
    minimap_width: f64,
) -> Vec<OverlayPlace> {
    let mut order: Vec<usize> = (0..widgets.len()).collect();
    order.sort_by(|&a, &b| widgets[a].stack.unwrap_or(0.0).total_cmp(&widgets[b].stack.unwrap_or(0.0)));
    let mut stacked = [0.0; 3];
    let mut places = vec![OverlayPlace::default(); widgets.len()];
    let right = format!("{}px", 2.0 * vertical_scrollbar_width + minimap_width);
    for index in order {
        let widget = &widgets[index];
        let place = &mut places[index];
        match widget.preference {
            Some(preference @ (0 | 1)) => {
                place.top = Some(if preference == 1 {
                    editor_height - widget.height - 2.0 * horizontal_scrollbar
                } else {
                    0.0
                });
                if widget.stack.is_some() {
                    let slot = usize::from(preference);
                    place.top = Some(stacked[slot]);
                    stacked[slot] += widget.width;
                } else {
                    place.right = Some(right.clone());
                }
            }
            Some(_) => {
                place.right = Some("50%".into());
                if widget.stack.is_some() {
                    place.top = Some(stacked[2]);
                    stacked[2] += widget.height;
                } else {
                    place.top = Some(0.0);
                }
            }
            None => {
                if let Some([top, left]) = widget.at {
                    place.top = Some(top);
                    place.left = Some(left);
                }
            }
        }
    }
    places
}

/// A glyph margin widget on the first view line of its range that shows.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GlyphRequest {
    pub line: usize,
    pub lane: usize,
    pub z_index: i32,
}

/// `GlyphMarginWidgets.prepareRender` for widgets: of those at one line
/// and lane only the one with the highest z-index shows.
pub fn glyph_winners(requests: &[GlyphRequest]) -> Vec<bool> {
    let mut winners = vec![false; requests.len()];
    for (index, request) in requests.iter().enumerate() {
        winners[index] = !requests.iter().enumerate().any(|(other, theirs)| {
            theirs.line == request.line
                && theirs.lane == request.lane
                && (theirs.z_index > request.z_index || (theirs.z_index == request.z_index && other < index))
        });
    }
    winners
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn above_falls_back_to_the_first_preference() {
        let mut widget = ContentWidget {
            preference: vec![1, 2],
            primary: Anchor { top: 0.0, left: 10.0, height: 20.0 },
            width: 50.0,
            height: 30.0,
            viewport_width: 200.0,
            viewport_height: 40.0,
            ..ContentWidget::default()
        };
        assert_eq!(widget.place(), Some(Placement { position: 1, top: -30.0, left: 10.0 }));
        widget.viewport_height = 100.0;
        assert_eq!(widget.place(), Some(Placement { position: 2, top: 20.0, left: 10.0 }));
    }

    #[test]
    fn stacked_widgets_pile_up_in_stack_order() {
        let widget = |stack| OverlayWidget { preference: Some(0), stack: Some(stack), width: 100.0, height: 20.0, at: None };
        let places = overlay_places(&[widget(2.0), widget(1.0)], 300.0, 12.0, 14.0, 0.0);
        assert_eq!((places[0].top, places[1].top), (Some(100.0), Some(0.0)));
    }
}
