//! Which view lines a model's lines make (Monaco's
//! `viewModel/viewModelLines.js` and `modelLineProjectionData.js`): soft
//! wrapping and folded lines, and the positions of one in the other.
//! Columns are 1-based UTF-16.

use std::rc::Rc;

use crate::line_breaks::{self, Breaks, Options};
use crate::model::TextModel;

/// One view line: a stretch of a model line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub line: usize,
    /// Which of the line's view lines this is, from 0.
    pub index: usize,
    /// The offsets in the model line it holds.
    pub start: usize,
    pub end: usize,
    /// The columns of indentation before it.
    pub indent: usize,
}

/// The view lines of a model, kept up to date by [`Projection::update`].
#[derive(Default)]
pub struct Projection {
    options: Options,
    /// The model's line stamps as of the last update.
    stamps: Vec<u64>,
    /// How each model line wraps; `None` when it does not.
    breaks: Vec<Option<Rc<Breaks>>>,
    /// The view lines before each model line, and one past the last.
    starts: Vec<usize>,
    hidden: Vec<(usize, usize)>,
    /// Counts the rebuilds.
    version: u64,
}

impl Projection {
    /// Whether any line wraps or is hidden; without either a view
    /// position is the model position.
    pub fn is_identity(&self) -> bool {
        self.options.column == -1 && self.hidden.is_empty()
    }

    /// Brings the view lines up to date with the model, the wrapping
    /// settings and the folded `hidden` line ranges (ascending).
    pub fn update(&mut self, model: &TextModel, options: &Options, hidden: &[(usize, usize)]) {
        let stamps = model.line_stamps();
        let same_options = self.options == *options;
        if same_options && self.hidden == hidden && self.stamps == stamps && !self.starts.is_empty() {
            return;
        }
        // Monaco breaks lines again from their earlier breaks when only
        // the wrapping column changed, which can differ from afresh.
        let only_column = !same_options && {
            let mut before = self.options.clone();
            before.column = options.column;
            before == *options
        };
        // Lines before and after the changed stretch keep their stamps.
        let prefix = self.stamps.iter().zip(stamps).take_while(|(a, b)| a == b).count();
        let suffix = self.stamps[prefix..]
            .iter()
            .rev()
            .zip(stamps[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let old = std::mem::take(&mut self.breaks);
        let mut breaks = Vec::with_capacity(stamps.len());
        for i in 0..stamps.len() {
            let kept = if i < prefix {
                old.get(i)
            } else if i >= stamps.len() - suffix {
                old.get(i + old.len() - stamps.len())
            } else {
                None
            };
            breaks.push(match kept {
                Some(kept) if same_options => kept.clone(),
                _ if options.column == -1 => None,
                kept => {
                    let text = model.line_content_units(i + 1).unwrap_or_default();
                    match kept {
                        Some(Some(previous))
                            if only_column
                                && !(options.wrap_escaped_line_feeds
                                    && line_breaks::wraps_at_line_feeds(&text)) =>
                        {
                            line_breaks::recompute(options, previous, &text).map(Rc::new)
                        }
                        _ => line_breaks::compute(options, &text, &[], false).map(Rc::new),
                    }
                }
            });
        }
        self.breaks = breaks;
        self.version += 1;
        self.stamps = stamps.to_vec();
        self.options = options.clone();
        self.hidden = hidden.to_vec();
        self.count();
    }

    fn count(&mut self) {
        let mut starts = Vec::with_capacity(self.breaks.len() + 1);
        let mut total = 0;
        let mut hidden = self.hidden.iter().peekable();
        for (i, breaks) in self.breaks.iter().enumerate() {
            let line = i + 1;
            starts.push(total);
            while hidden.peek().is_some_and(|&&(_, end)| end < line) {
                hidden.next();
            }
            if !hidden.peek().is_some_and(|&&(start, _)| start <= line) {
                total += breaks.as_ref().map_or(1, |b| b.offsets.len());
            }
        }
        // There is always a line to show.
        if total == 0 && !self.breaks.is_empty() {
            let shown = self.breaks[0].as_ref().map_or(1, |b| b.offsets.len());
            for start in starts.iter_mut().skip(1) {
                *start = shown;
            }
            total = shown;
        }
        starts.push(total);
        self.starts = starts;
    }

    /// A number that changes whenever the view lines do.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn view_line_count(&self) -> usize {
        self.starts.last().copied().unwrap_or(1).max(1)
    }

    /// How many view lines come before a model line.
    pub fn view_lines_before(&self, line: usize) -> usize {
        self.starts.get(line.saturating_sub(1)).copied().unwrap_or(0)
    }

    /// How many view lines a model line makes; 0 when hidden.
    pub fn view_lines_of(&self, line: usize) -> usize {
        match (self.starts.get(line.saturating_sub(1)), self.starts.get(line)) {
            (Some(&from), Some(&to)) => to - from,
            _ => 0,
        }
    }

    /// The model line a view line shows, and which of its view lines.
    fn locate(&self, view_line: usize) -> (usize, usize) {
        let at = view_line.clamp(1, self.view_line_count()) - 1;
        // The last line starting at or before `at` that shows anything.
        let line = self.starts.partition_point(|&start| start <= at);
        let line = line.clamp(1, self.breaks.len().max(1));
        (line, at - self.starts.get(line - 1).copied().unwrap_or(0))
    }

    fn breaks_of(&self, line: usize) -> Option<&Breaks> {
        self.breaks.get(line - 1).and_then(|b| b.as_deref())
    }

    /// The view line's stretch of its model line, `length` long.
    pub fn segment(&self, view_line: usize, length: impl FnOnce(usize) -> usize) -> Segment {
        let (line, index) = self.locate(view_line);
        match self.breaks_of(line) {
            Some(b) => Segment {
                line,
                index,
                start: if index == 0 { 0 } else { b.offsets[index - 1] },
                end: b.offsets[index],
                indent: if index == 0 { 0 } else { b.indent as usize },
            },
            None => Segment { line, index: 0, start: 0, end: length(line), indent: 0 },
        }
    }

    /// The view position of a model position. A hidden line's position is
    /// at the end of the view line before it.
    pub fn view_position(&self, line: usize, column: usize) -> (usize, usize) {
        let line = line.clamp(1, self.breaks.len().max(1));
        let before = self.view_lines_before(line);
        if self.view_lines_of(line) == 0 {
            let view_line = before.max(1);
            let (above, index) = self.locate(view_line);
            let column = match self.breaks_of(above) {
                Some(b) => {
                    let start = if index == 0 { 0 } else { b.offsets[index - 1] };
                    b.offsets[index] - start + if index == 0 { 0 } else { b.indent as usize } + 1
                }
                None => usize::MAX,
            };
            return (view_line, column);
        }
        let offset = column.saturating_sub(1);
        match self.breaks_of(line) {
            Some(b) => {
                // A position at a break is on the line after it.
                let index = b.offsets.partition_point(|&end| end <= offset).min(b.offsets.len() - 1);
                let start = if index == 0 { 0 } else { b.offsets[index - 1] };
                let indent = if index == 0 { 0 } else { b.indent as usize };
                (before + index + 1, offset - start + indent + 1)
            }
            None => (before + 1, column),
        }
    }

    /// The model position of a view position.
    pub fn model_position(&self, view_line: usize, column: usize) -> (usize, usize) {
        let (line, index) = self.locate(view_line);
        let offset = column.saturating_sub(1);
        match self.breaks_of(line) {
            Some(b) if index > 0 => (line, b.offsets[index - 1] + offset.saturating_sub(b.indent as usize) + 1),
            _ => (line, offset + 1),
        }
    }
}
