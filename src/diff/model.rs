use std::ops::Range;

use anyhow::Result;
use gpui::SharedString;
use rustc_hash::FxHashSet;
use syntax::{Language, Span};
use vcs::ObjectId;
use vcs::diff::{DiffOptions, Hunk};
use vcs::partial::HunkKey;

/// Where one side of a comparison comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The file does not exist on this side.
    Empty,
    Blob(ObjectId),
    /// The file in `HEAD` when the comparison is read, or nothing when `HEAD` lacks it.
    Head,
    /// The file in the index when the comparison is read, or nothing when the index lacks it.
    Index,
    /// The file in the working tree.
    Worktree,
}

/// One file to compare: its two versions and how to name them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffRequest {
    pub repo: usize,
    pub path: String,
    pub old_path: String,
    pub old: Source,
    pub new: Source,
    pub old_label: SharedString,
    pub new_label: SharedString,
}

/// One version of the compared text, ready to draw.
pub struct Side {
    pub text: String,
    pub lines: Vec<Range<usize>>,
    pub highlights: Vec<Vec<Span>>,
    pub headers: Vec<Option<u32>>,
}

impl Side {
    fn new(text: String, language: Option<Language>) -> Self {
        let lines = vcs::diff::line_ranges(&text);
        let (highlights, headers) = match language {
            Some(language) => (
                syntax::highlight_lines(language, &text),
                syntax::definition_headers(language, &text),
            ),
            None => (vec![Vec::new(); lines.len()], vec![None; lines.len()]),
        };
        Self {
            text,
            lines,
            highlights,
            headers,
        }
    }

    pub fn line(&self, line: u32) -> &str {
        &self.text[self.lines[line as usize].clone()]
    }

    pub fn len(&self) -> u32 {
        self.lines.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The definition around `line`, as its first line without the opening brace.
    pub fn header(&self, line: u32) -> Option<String> {
        let header = (*self.headers.get(line as usize)?)?;
        let text = self.line(header).trim();
        Some(text.trim_end_matches('{').trim_end().to_owned())
    }
}

pub struct TextDiff {
    pub old: Side,
    pub new: Side,
    pub hunks: Vec<Hunk>,
    /// The key of each hunk, which names it when choosing what to commit.
    pub keys: Vec<HunkKey>,
    /// Whether the file can be committed or rolled back one hunk at a time.
    pub splittable: bool,
}

pub enum DiffContent {
    Text(std::sync::Arc<TextDiff>),
    Binary { old_size: usize, new_size: usize },
}

/// Reads both versions of `request` and compares them.
pub fn load(repo: &vcs::Repo, request: &DiffRequest, options: DiffOptions) -> Result<DiffContent> {
    let gix = repo.gix();
    let read = |source: &Source, path: &str| -> Result<Vec<u8>> {
        Ok(match source {
            Source::Empty => Vec::new(),
            Source::Blob(id) => vcs::content::blob(&gix, *id)?,
            Source::Head => match vcs::content::head_blob(&gix, path)? {
                Some(id) => vcs::content::blob(&gix, id)?,
                None => Vec::new(),
            },
            Source::Index => match vcs::content::index_blob(&gix, path)? {
                Some(id) => vcs::content::blob(&gix, id)?,
                None => Vec::new(),
            },
            Source::Worktree => vcs::content::worktree_file(repo.root(), path)?.unwrap_or_default(),
        })
    };
    let old = read(&request.old, &request.old_path)?;
    let new = read(&request.new, &request.path)?;
    if vcs::diff::is_binary(&old) || vcs::diff::is_binary(&new) {
        return Ok(DiffContent::Binary {
            old_size: old.len(),
            new_size: new.len(),
        });
    }
    let splittable = vcs::partial::splittable(&old, &new);
    let old_text = vcs::diff::decode(&old);
    let new_text = vcs::diff::decode(&new);
    let hunks = vcs::diff::diff(&old_text, &new_text, options);
    let keys = vcs::partial::hunk_keys(&old_text, &new_text, &hunks);
    Ok(DiffContent::Text(std::sync::Arc::new(TextDiff {
        old: Side::new(old_text, Language::for_path(&request.old_path)),
        new: Side::new(new_text, Language::for_path(&request.path)),
        hunks,
        keys,
        splittable,
    })))
}

/// Unchanged lines kept visible around each change when the rest is folded.
pub const CONTEXT: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Segment {
    /// Unchanged lines shown on both sides.
    Equal { old: u32, new: u32, len: u32 },
    /// Unchanged lines folded into one row.
    Fold { old: u32, new: u32, len: u32 },
    /// A change: `old_len` lines on the left became `new_len` lines on the right.
    Change {
        hunk: u32,
        old: u32,
        old_len: u32,
        new: u32,
        new_len: u32,
    },
}

impl Segment {
    /// Rows the segment takes on the left, on the right, and when both scroll together.
    fn rows(&self) -> (u32, u32, u32) {
        match *self {
            Segment::Equal { len, .. } => (len, len, len),
            Segment::Fold { .. } => (1, 1, 1),
            Segment::Change {
                old_len, new_len, ..
            } => (old_len, new_len, old_len.max(new_len)),
        }
    }
}

/// The rows of a comparison: which lines show where, and how the two sides scroll together.
#[derive(Clone, Debug, Default)]
pub struct DiffLayout {
    pub segments: Vec<Segment>,
    /// For each segment, its first row on the left, on the right, and in shared scrolling.
    starts: Vec<(u32, u32, u32)>,
    pub old_rows: u32,
    pub new_rows: u32,
    pub shared_rows: u32,
}

/// What a row of one side shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowContent {
    Line { line: u32, changed: Option<u32> },
    Fold { segment: u32, len: u32 },
}

impl DiffLayout {
    /// Lays out `diff`; with `collapse`, unchanged stretches away from changes fold, except the
    /// folds that start at an old line in `expanded`.
    pub fn new(diff: &TextDiff, collapse: bool, expanded: &FxHashSet<u32>) -> Self {
        let mut segments = Vec::new();
        let mut old = 0u32;
        let mut new = 0u32;
        let push_equal =
            |segments: &mut Vec<Segment>, old: u32, new: u32, len: u32, first: bool, last: bool| {
                if len == 0 {
                    return;
                }
                let keep_before = if first { 0 } else { CONTEXT };
                let keep_after = if last { 0 } else { CONTEXT };
                if !collapse
                    || len <= keep_before + keep_after + 1
                    || expanded.contains(&(old + keep_before))
                {
                    segments.push(Segment::Equal { old, new, len });
                    return;
                }
                if keep_before > 0 {
                    segments.push(Segment::Equal {
                        old,
                        new,
                        len: keep_before,
                    });
                }
                let folded = len - keep_before - keep_after;
                segments.push(Segment::Fold {
                    old: old + keep_before,
                    new: new + keep_before,
                    len: folded,
                });
                if keep_after > 0 {
                    segments.push(Segment::Equal {
                        old: old + keep_before + folded,
                        new: new + keep_before + folded,
                        len: keep_after,
                    });
                }
            };
        for (index, hunk) in diff.hunks.iter().enumerate() {
            let len = hunk.old.start - old;
            push_equal(&mut segments, old, new, len, index == 0, false);
            segments.push(Segment::Change {
                hunk: index as u32,
                old: hunk.old.start,
                old_len: hunk.old.len() as u32,
                new: hunk.new.start,
                new_len: hunk.new.len() as u32,
            });
            old = hunk.old.end;
            new = hunk.new.end;
        }
        push_equal(
            &mut segments,
            old,
            new,
            diff.old.len() - old,
            diff.hunks.is_empty(),
            true,
        );

        let mut starts = Vec::with_capacity(segments.len());
        let (mut left, mut right, mut shared) = (0u32, 0u32, 0u32);
        for segment in &segments {
            starts.push((left, right, shared));
            let (l, r, s) = segment.rows();
            left += l;
            right += r;
            shared += s;
        }
        Self {
            segments,
            starts,
            old_rows: left,
            new_rows: right,
            shared_rows: shared,
        }
    }

    fn segment_at_shared(&self, row: f32) -> usize {
        let row = row.max(0.);
        match self
            .starts
            .binary_search_by(|start| (start.2 as f32).total_cmp(&row))
        {
            Ok(index) => {
                // Several empty segments can start at the same row; take the last.
                let mut index = index;
                while index + 1 < self.starts.len() && self.starts[index + 1].2 as f32 == row {
                    index += 1;
                }
                index
            }
            Err(index) => index.saturating_sub(1),
        }
    }

    /// The row of each side that scrolls level with shared row `row`.
    pub fn side_rows(&self, row: f32) -> (f32, f32) {
        if self.segments.is_empty() {
            return (row, row);
        }
        let index = self.segment_at_shared(row);
        let (left, right, shared) = self.starts[index];
        let (l, r, s) = self.segments[index].rows();
        let within = (row - shared as f32).clamp(0., s as f32);
        let fraction = if s == 0 { 0. } else { within / s as f32 };
        (
            left as f32 + fraction * l as f32,
            right as f32 + fraction * r as f32,
        )
    }

    /// The shared row where change `hunk` starts.
    pub fn shared_row_of_hunk(&self, hunk: u32) -> Option<u32> {
        self.segments
            .iter()
            .position(
                |segment| matches!(segment, Segment::Change { hunk: index, .. } if *index == hunk),
            )
            .map(|index| self.starts[index].2)
    }

    /// The first row of `segment` on each side.
    pub fn segment_rows(&self, segment: usize) -> (u32, u32, u32) {
        self.starts[segment]
    }

    /// What row `row` of the left (`old`) or right side shows.
    pub fn row_content(&self, old_side: bool, row: u32) -> Option<RowContent> {
        let index = match self
            .starts
            .binary_search_by(|start| if old_side { start.0 } else { start.1 }.cmp(&row))
        {
            Ok(mut index) => {
                while index + 1 < self.starts.len()
                    && (if old_side {
                        self.starts[index + 1].0
                    } else {
                        self.starts[index + 1].1
                    }) == row
                {
                    index += 1;
                }
                // Skip segments that take no rows on this side.
                while index < self.segments.len() && {
                    let (l, r, _) = self.segments[index].rows();
                    (if old_side { l } else { r }) == 0
                } {
                    index += 1;
                }
                index
            }
            Err(index) => index.checked_sub(1)?,
        };
        let segment = self.segments.get(index)?;
        let first = if old_side {
            self.starts[index].0
        } else {
            self.starts[index].1
        };
        let offset = row - first;
        Some(match *segment {
            Segment::Equal { old, new, len } if offset < len => RowContent::Line {
                line: if old_side { old } else { new } + offset,
                changed: None,
            },
            Segment::Fold { len, .. } if offset == 0 => RowContent::Fold {
                segment: index as u32,
                len,
            },
            Segment::Change {
                hunk,
                old,
                old_len,
                new,
                new_len,
            } => {
                let (start, len) = if old_side {
                    (old, old_len)
                } else {
                    (new, new_len)
                };
                if offset >= len {
                    return None;
                }
                RowContent::Line {
                    line: start + offset,
                    changed: Some(hunk),
                }
            }
            _ => return None,
        })
    }
}

/// A row of the unified view, where both sides share one column of lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnifiedRow {
    Equal { old: u32, new: u32 },
    Fold { segment: u32, len: u32 },
    Removed { line: u32, hunk: u32 },
    Added { line: u32, hunk: u32 },
}

/// Lists the rows of the unified view: removed lines of a change above its added lines.
pub fn unified_rows(layout: &DiffLayout) -> Vec<UnifiedRow> {
    let mut rows = Vec::with_capacity(layout.shared_rows as usize);
    for (index, segment) in layout.segments.iter().enumerate() {
        match *segment {
            Segment::Equal { old, new, len } => {
                rows.extend((0..len).map(|offset| UnifiedRow::Equal {
                    old: old + offset,
                    new: new + offset,
                }));
            }
            Segment::Fold { len, .. } => rows.push(UnifiedRow::Fold {
                segment: index as u32,
                len,
            }),
            Segment::Change {
                hunk,
                old,
                old_len,
                new,
                new_len,
            } => {
                rows.extend((old..old + old_len).map(|line| UnifiedRow::Removed { line, hunk }));
                rows.extend((new..new + new_len).map(|line| UnifiedRow::Added { line, hunk }));
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_diff(old: &str, new: &str) -> TextDiff {
        let hunks = vcs::diff::diff(old, new, DiffOptions::default());
        TextDiff {
            old: Side::new(old.to_owned(), None),
            new: Side::new(new.to_owned(), None),
            keys: vcs::partial::hunk_keys(old, new, &hunks),
            hunks,
            splittable: true,
        }
    }

    fn numbered(count: u32) -> String {
        (1..=count).map(|line| format!("line {line}\n")).collect()
    }

    #[test]
    fn folds_long_unchanged_stretches_but_keeps_context() {
        let old = numbered(40);
        let new = old.replace("line 20\n", "line twenty\n");
        let diff = text_diff(&old, &new);
        let layout = DiffLayout::new(&diff, true, &FxHashSet::default());
        assert_eq!(
            layout.segments,
            vec![
                Segment::Fold {
                    old: 0,
                    new: 0,
                    len: 15
                },
                Segment::Equal {
                    old: 15,
                    new: 15,
                    len: 4
                },
                Segment::Change {
                    hunk: 0,
                    old: 19,
                    old_len: 1,
                    new: 19,
                    new_len: 1
                },
                Segment::Equal {
                    old: 20,
                    new: 20,
                    len: 4
                },
                Segment::Fold {
                    old: 24,
                    new: 24,
                    len: 16
                },
            ]
        );
        assert_eq!(layout.old_rows, 11);
        // Unfolding one stretch shows its lines.
        let mut expanded = FxHashSet::default();
        expanded.insert(0);
        let layout = DiffLayout::new(&diff, true, &expanded);
        assert_eq!(
            layout.segments[0],
            Segment::Equal {
                old: 0,
                new: 0,
                len: 19
            }
        );
    }

    #[test]
    fn sides_scroll_together_through_uneven_changes() {
        let old = "a\nb\nc\n";
        let new = "a\nx1\nx2\nx3\nx4\nc\n";
        let diff = text_diff(old, new);
        let layout = DiffLayout::new(&diff, false, &FxHashSet::default());
        assert_eq!(layout.shared_rows, 6);
        assert_eq!(layout.side_rows(0.), (0., 0.));
        assert_eq!(layout.side_rows(1.), (1., 1.));
        // Halfway through the change the left moved half its single line.
        assert_eq!(layout.side_rows(3.), (1.5, 3.));
        assert_eq!(layout.side_rows(5.), (2., 5.));
        assert_eq!(layout.shared_row_of_hunk(0), Some(1));
    }

    #[test]
    fn rows_of_each_side_show_their_lines() {
        let old = "a\nb\nc\n";
        let new = "a\nc\nd\n";
        let diff = text_diff(old, new);
        let layout = DiffLayout::new(&diff, false, &FxHashSet::default());
        assert_eq!(
            layout.row_content(true, 1),
            Some(RowContent::Line {
                line: 1,
                changed: Some(0)
            })
        );
        assert_eq!(
            layout.row_content(false, 1),
            Some(RowContent::Line {
                line: 1,
                changed: None
            })
        );
        assert_eq!(
            layout.row_content(false, 2),
            Some(RowContent::Line {
                line: 2,
                changed: Some(1)
            })
        );
        assert_eq!(layout.row_content(false, 3), None);
        let rows = unified_rows(&layout);
        assert_eq!(
            rows,
            vec![
                UnifiedRow::Equal { old: 0, new: 0 },
                UnifiedRow::Removed { line: 1, hunk: 0 },
                UnifiedRow::Equal { old: 2, new: 1 },
                UnifiedRow::Added { line: 2, hunk: 1 },
            ]
        );
    }
}
