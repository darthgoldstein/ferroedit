//! Inserting a snippet and walking its tabstops
//! (`snippetController2.js`, `snippetSession.js`). The edit, the
//! decorations and the selections are applied by the caller.

use std::collections::HashMap;

use crate::suggest::{expand_snippet, SnippetPlaceholder};

/// `[startLine, startColumn, endLine, endColumn]`.
pub type Range4 = [i64; 4];

/// The wall clock a snippet's `CURRENT_*` variables read.
#[derive(Debug, Default, Clone, Copy)]
pub struct Clock {
    pub year: i64,
    /// 1 to 12.
    pub month: u32,
    pub date: u32,
    /// 0 is Sunday.
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub millisecond: u32,
    pub unix_millis: i64,
}

/// What a snippet's variables resolve from, apart from the cursor.
#[derive(Debug, Default)]
pub struct Surroundings {
    pub path: String,
    pub clipboard: Vec<u16>,
    pub clock: Clock,
}

/// One cursor the snippet is inserted at.
#[derive(Debug, Default)]
pub struct Cursor {
    pub selection: Range4,
    /// The selection's active end: `(line, column)`.
    pub position: (i64, i64),
    pub word: Vec<u16>,
    /// The selected text, or what was last typed over.
    pub selected: Vec<u16>,
    pub random: String,
    pub random_hex: String,
    pub uuid: String,
}

const DAYS: [&str; 7] =
    ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September",
    "October", "November", "December",
];

fn variables(
    around: &Surroundings,
    cursor: &Cursor,
    index: usize,
    line: &[u16],
) -> HashMap<String, Vec<u16>> {
    let clock = around.clock;
    let path = around.path.as_str();
    let segments: Vec<&str> = path.split('/').collect();
    let filename = segments.last().copied().unwrap_or("");
    let base = filename.rfind('.').map_or(filename, |dot| &filename[..dot]);
    let directory = segments[..segments.len() - 1].join("/");
    let directory_base =
        segments.len().checked_sub(2).map_or("", |parent| segments[parent]);
    let day = DAYS[clock.weekday as usize % 7];
    let month = MONTHS[(clock.month.max(1) as usize - 1) % 12];
    let text = |value: &str| value.encode_utf16().collect::<Vec<u16>>();
    let two = |value: u32| text(&format!("{value:02}"));
    let line_number = cursor.position.0;
    let mut out = HashMap::new();
    for (name, value) in [
        ("SELECTION", cursor.selected.clone()),
        ("TM_SELECTED_TEXT", cursor.selected.clone()),
        ("TM_CURRENT_LINE", line.to_vec()),
        ("TM_CURRENT_WORD", cursor.word.clone()),
        ("TM_LINE_INDEX", text(&(line_number - 1).to_string())),
        ("TM_LINE_NUMBER", text(&line_number.to_string())),
        ("TM_FILENAME", text(filename)),
        ("TM_FILENAME_BASE", text(base)),
        ("TM_DIRECTORY", text(&directory)),
        ("TM_DIRECTORY_BASE", text(directory_base)),
        ("TM_FILEPATH", text(path)),
        ("RELATIVE_FILEPATH", text(path.strip_prefix('/').unwrap_or(path))),
        ("CLIPBOARD", around.clipboard.clone()),
        ("CURRENT_YEAR", text(&clock.year.to_string())),
        ("CURRENT_YEAR_SHORT", two((clock.year % 100) as u32)),
        ("CURRENT_MONTH", two(clock.month)),
        ("CURRENT_DATE", two(clock.date)),
        ("CURRENT_HOUR", two(clock.hour)),
        ("CURRENT_MINUTE", two(clock.minute)),
        ("CURRENT_SECOND", two(clock.second)),
        ("CURRENT_MILLISECOND", text(&format!("{:03}", clock.millisecond))),
        ("CURRENT_DAY_NAME", text(day)),
        ("CURRENT_DAY_NAME_SHORT", text(&day[..3])),
        ("CURRENT_MONTH_NAME", text(month)),
        ("CURRENT_MONTH_NAME_SHORT", text(&month[..3])),
        ("CURRENT_SECONDS_UNIX", text(&clock.unix_millis.div_euclid(1000).to_string())),
        ("CURRENT_MILLISECONDS_UNIX", text(&clock.unix_millis.to_string())),
        ("RANDOM", text(&cursor.random)),
        ("RANDOM_HEX", text(&cursor.random_hex)),
        ("UUID", text(&cursor.uuid)),
        ("CURSOR_INDEX", text(&index.to_string())),
        ("CURSOR_NUMBER", text(&(index + 1).to_string())),
    ] {
        out.insert(name.to_string(), value);
    }
    out
}

/// `\s` in a JavaScript pattern.
fn is_space(unit: u16) -> bool {
    matches!(
        unit,
        9..=13 | 32 | 160 | 5760 | 8192..=8202 | 8232 | 8233 | 8239 | 8287 | 12288 | 65279
    )
}

fn leading_space(text: &[u16]) -> usize {
    text.iter().take_while(|&&unit| is_space(unit)).count()
}

fn lines(text: &[u16]) -> Vec<&[u16]> {
    text.split(|&unit| unit == u16::from(b'\n')).collect()
}

/// `adjustWhitespace`: every line's indentation normalized, the lines
/// after the first also indented like the line they go into, and the
/// placeholders moved to match.
fn indent(
    text: &[u16],
    leading: &[u16],
    normalize: &impl Fn(&[u16]) -> Vec<u16>,
    placeholders: &mut [SnippetPlaceholder],
) -> Vec<u16> {
    let original = lines(text);
    let adjusted: Vec<Vec<u16>> = original
        .iter()
        .enumerate()
        .map(|(index, &line)| {
            if index == 0 {
                normalize(line)
            } else {
                normalize(&[leading, line].concat())
            }
        })
        .collect();
    let joined = adjusted.join(&u16::from(b'\n'));
    let map = |offset: usize| {
        let mut remaining = offset;
        let mut out = 0;
        for (before, after) in original.iter().zip(&adjusted) {
            if remaining <= before.len() {
                let old_space = leading_space(before);
                let new_space = leading_space(after);
                let column = if remaining <= old_space {
                    if old_space == 0 {
                        remaining
                    } else {
                        (remaining as f64 * new_space as f64 / old_space as f64 + 0.5) as usize
                    }
                } else {
                    new_space + (remaining - old_space)
                };
                return out + column.min(after.len());
            }
            remaining -= before.len() + 1;
            out += after.len() + 1;
        }
        joined.len()
    };
    for placeholder in placeholders {
        for range in &mut placeholder.ranges {
            *range = (map(range.0), map(range.1));
        }
    }
    joined
}

/// The range of `text[from..to]` once `text` is inserted at `start`.
pub fn offset_range(start: (i64, i64), text: &[u16], from: usize, to: usize) -> Range4 {
    let at = |offset: usize| {
        let before = lines(&text[..offset.min(text.len())]);
        match before.as_slice() {
            [only] => (start.0, start.1 + only.len() as i64),
            [.., last] => (start.0 + before.len() as i64 - 1, last.len() as i64 + 1),
            [] => start,
        }
    };
    let (from, to) = (at(from), at(to));
    [from.0, from.1, to.0, to.1]
}

/// One edit of the insertion.
#[derive(Debug)]
pub struct Edit {
    pub range: Range4,
    pub text: Vec<u16>,
}

/// One placeholder decoration.
#[derive(Debug, PartialEq, Eq)]
pub struct Mark {
    pub range: Range4,
    /// `description` counts the tabstops from 1 to 4.
    pub level: u32,
    /// The final tabstop's class.
    pub finish: bool,
}

/// The tabstops of one index, as positions in the marks.
#[derive(Debug)]
pub struct Group {
    pub index: u32,
    pub marks: Vec<usize>,
    pub choice: Option<Vec<Vec<u16>>>,
}

/// What inserting a snippet does.
#[derive(Debug)]
pub struct Plan {
    pub edits: Vec<Edit>,
    /// The selections after the edit.
    pub selections: Vec<Range4>,
    /// No tabstop to visit: nothing to walk.
    pub trivial: bool,
    /// The first cursor's placeholders, which are the ones tracked.
    pub marks: Vec<Mark>,
}

/// Where the tabstops of `index` come in the walk: `$0` last.
fn order(index: u32) -> u64 {
    if index == 0 {
        u64::MAX
    } else {
        u64::from(index)
    }
}

/// `overwrite` is how much to replace before and after each cursor;
/// `line_of` gives a line's text and `normalize` is the model's
/// `normalizeIndentation`.
#[allow(clippy::too_many_arguments)]
pub fn insert(
    template: &[u16],
    cursors: &[Cursor],
    around: &Surroundings,
    overwrite: (i64, i64),
    adjust_whitespace: bool,
    line_of: impl Fn(i64) -> Vec<u16>,
    normalize: impl Fn(&[u16]) -> Vec<u16>,
) -> (Plan, Vec<Group>) {
    let (before, after) = overwrite;
    let mut edits = Vec::new();
    let mut all: Vec<((i64, i64), Vec<u16>, Vec<SnippetPlaceholder>)> = Vec::new();
    for (index, cursor) in cursors.iter().enumerate() {
        let (line, column) = cursor.position;
        let range = if before != 0 || after != 0 {
            [line, (column - before).max(1), line, column + after]
        } else {
            cursor.selection
        };
        let values = variables(around, cursor, index, &line_of(line));
        let mut expanded = expand_snippet(template, &values);
        if adjust_whitespace {
            let into = line_of(range[0]);
            let head = &into[..((range[1] - 1).max(0) as usize).min(into.len())];
            let leading = &head[..leading_space(head)];
            expanded.text =
                indent(&expanded.text, leading, &normalize, &mut expanded.placeholders);
        }
        edits.push(Edit { range, text: expanded.text.clone() });
        all.push(((range[0], range[1]), expanded.text, expanded.placeholders));
    }

    let mut selections = Vec::new();
    let mut marks = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    let mut first_stop = false;
    if let Some((start, text, placeholders)) = all.first() {
        let mut ordered: Vec<&SnippetPlaceholder> = placeholders.iter().collect();
        ordered.sort_by_key(|placeholder| order(placeholder.index));
        if let Some(first) = ordered.first().map(|placeholder| placeholder.index) {
            first_stop = true;
            for placeholder in ordered.iter().filter(|p| p.index == first) {
                for &(from, to) in &placeholder.ranges {
                    selections.push(offset_range(*start, text, from, to));
                }
            }
        }
        for placeholder in placeholders {
            let group = match groups.iter().position(|g| g.index == placeholder.index) {
                Some(found) => &mut groups[found],
                None => {
                    groups.push(Group {
                        index: placeholder.index,
                        marks: Vec::new(),
                        choice: None,
                    });
                    groups.last_mut().expect("just pushed")
                }
            };
            for &(from, to) in &placeholder.ranges {
                group.marks.push(marks.len());
                marks.push(Mark {
                    range: offset_range(*start, text, from, to),
                    level: placeholder.index.saturating_add(1).min(4),
                    finish: placeholder.index == 0,
                });
            }
            if placeholder.choice.is_some() {
                group.choice.clone_from(&placeholder.choice);
            }
        }
        groups.sort_by_key(|group| order(group.index));
    }
    if !first_stop {
        selections = all
            .iter()
            .map(|(start, text, _)| offset_range(*start, text, text.len(), text.len()))
            .collect();
    }
    let only_final_at_end = all.iter().all(|(_, text, placeholders)| {
        placeholders
            .iter()
            .all(|p| p.index == 0 && p.ranges.iter().all(|range| range.1 == text.len()))
    });
    let trivial = (!first_stop || only_final_at_end) && after == 0;
    (Plan { edits, selections, trivial, marks }, groups)
}

/// Where a move through the tabstops lands.
#[derive(Debug, PartialEq, Eq)]
pub enum Move {
    /// Select the group at this place. `finish` ends the session: the
    /// final tabstop, reached by moving forward.
    To { group: usize, finish: bool },
    /// Past the last one going forward ends the session.
    Past { cancel: bool },
}

/// The walk through one inserted snippet.
#[derive(Debug)]
pub struct Walk {
    groups: Vec<Group>,
    at: i64,
    version: i64,
}

impl Walk {
    /// `version` is the model's after the insertion.
    pub fn new(groups: Vec<Group>, version: i64) -> Walk {
        Walk { groups, at: -1, version }
    }

    pub fn set_version(&mut self, version: i64) {
        self.version = version;
    }

    pub fn group(&self, at: usize) -> Option<&Group> {
        self.groups.get(at)
    }

    /// The group the cursor was last moved to.
    pub fn current(&self) -> Option<&Group> {
        usize::try_from(self.at).ok().and_then(|at| self.groups.get(at))
    }

    pub fn step(&mut self, delta: i64) -> Move {
        let index = self.at + delta;
        match usize::try_from(index).ok().and_then(|i| self.groups.get(i).map(|g| (i, g.index))) {
            Some((group, tabstop)) => {
                self.at = index;
                let last = group == self.groups.len() - 1;
                let finish = delta > 0 && self.groups.len() > 1 && last && tabstop == 0;
                Move::To { group, finish }
            }
            None => Move::Past { cancel: delta > 0 },
        }
    }

    /// A change to the model ends the walk on a reload, or an undo
    /// back past the insertion.
    pub fn ends_on_change(&self, flush: bool, undoing: bool, version: i64) -> bool {
        flush || (undoing && version < self.version)
    }
}

/// Whether the cursor is still in one of the current tabstop's ranges.
pub fn cursor_inside(ranges: &[Range4], line: i64, column: i64) -> bool {
    ranges.iter().any(|&[start_line, start_column, end_line, end_column]| {
        let contains = line >= start_line
            && line <= end_line
            && !(line == start_line && column < start_column)
            && !(line == end_line && column > end_column);
        contains || (start_line == line && column >= start_column && column <= end_column)
    })
}

/// The choice list's `(filterText, sortText)` per option: with the
/// current text one of the options, each filter text starts with it so
/// that every option stays listed.
pub fn choice_keys(options: &[Vec<u16>], current: &[u16]) -> Vec<(Vec<u16>, Vec<u16>)> {
    let prefixed = options.iter().any(|option| option == current);
    options
        .iter()
        .enumerate()
        .map(|(index, option)| {
            let filter = if prefixed {
                [current, &[u16::from(b'_')], option].concat()
            } else {
                option.clone()
            };
            (filter, vec![u16::from(b'a'); index + 1])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn run(template: &str, line: &str, column: i64) -> (Plan, Vec<Group>) {
        let cursor = Cursor {
            selection: [1, column, 1, column],
            position: (1, column),
            ..Default::default()
        };
        let around = Surroundings { path: "/a/b/c.test.ts".into(), ..Default::default() };
        let line = units(line);
        insert(
            &units(template),
            &[cursor],
            &around,
            (0, 0),
            true,
            |_| line.clone(),
            |text| text.to_vec(),
        )
    }

    #[test]
    fn inserts_with_indentation_and_walks() {
        let (plan, groups) = run("if (${1:x}) {\n\t$0\n}", "  ", 3);
        assert_eq!(plan.edits[0].text, units("if (x) {\n  \t\n  }"));
        assert_eq!(plan.selections, [[1, 7, 1, 8]]);
        assert!(!plan.trivial);
        assert_eq!(plan.marks[1], Mark { range: [2, 4, 2, 4], level: 1, finish: true });
        let mut walk = Walk::new(groups, 5);
        assert_eq!(walk.step(1), Move::To { group: 0, finish: false });
        assert_eq!(walk.step(1), Move::To { group: 1, finish: true });
        assert_eq!(walk.step(1), Move::Past { cancel: true });
        assert_eq!(walk.step(-1), Move::To { group: 0, finish: false });
        assert_eq!(walk.step(-1), Move::Past { cancel: false });
        assert!(walk.ends_on_change(false, true, 4) && !walk.ends_on_change(false, true, 5));
    }

    #[test]
    fn variables_and_trivial_snippets() {
        let (plan, groups) =
            run("$TM_FILENAME_BASE $TM_DIRECTORY_BASE $CURRENT_DAY_NAME_SHORT", "", 1);
        assert_eq!(plan.edits[0].text, units("c.test b Sun"));
        assert!(plan.trivial && groups.is_empty());
        assert_eq!(plan.selections, [[1, 13, 1, 13]]);
    }

    #[test]
    fn choices_and_containment() {
        let options = [units("a"), units("b")];
        assert_eq!(choice_keys(&options, &units("b"))[0].0, units("b_a"));
        assert_eq!(choice_keys(&options, &units("c"))[1], (units("b"), units("aa")));
        assert!(cursor_inside(&[[1, 2, 2, 3]], 2, 1));
        assert!(!cursor_inside(&[[1, 2, 2, 3]], 2, 4));
    }
}
