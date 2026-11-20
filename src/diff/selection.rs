use std::borrow::Cow;
use std::sync::Arc;

use super::model::{DiffLayout, RowContent, Segment, Side, TextDiff, UnifiedRow};
use crate::text_selection::{Place, TextSelection};

/// The column of lines a selection of a comparison is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    /// The left side of a side-by-side comparison.
    Old,
    /// The right side of a side-by-side comparison.
    New,
    /// The single column of a unified comparison.
    Unified,
}

impl Pane {
    pub fn is_old(self) -> bool {
        self == Pane::Old
    }
}

/// Text selected in one column of a comparison, by rows as they are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffSelection {
    pub pane: Pane,
    pub range: TextSelection,
}

/// The rows of a comparison as laid out, which selections count in.
#[derive(Clone)]
pub struct Rows {
    pub diff: Arc<TextDiff>,
    pub layout: Arc<DiffLayout>,
    pub unified: Arc<Vec<UnifiedRow>>,
}

impl Rows {
    pub fn count(&self, pane: Pane) -> u32 {
        match pane {
            Pane::Old => self.layout.old_rows,
            Pane::New => self.layout.new_rows,
            Pane::Unified => self.unified.len() as u32,
        }
    }

    /// The text row `row` of `pane` stands for: a line, or the lines a fold hides.
    pub fn text(&self, pane: Pane, row: u32) -> Cow<'_, str> {
        match pane {
            Pane::Old | Pane::New => {
                let old_side = pane.is_old();
                let side = if old_side {
                    &self.diff.old
                } else {
                    &self.diff.new
                };
                match self.layout.row_content(old_side, row) {
                    Some(RowContent::Line { line, .. }) => Cow::Borrowed(side.line(line)),
                    Some(RowContent::Fold { segment, len }) => {
                        let (old, new) = self.fold_starts(segment);
                        Cow::Owned(lines(side, if old_side { old } else { new }, len))
                    }
                    None => Cow::Borrowed(""),
                }
            }
            Pane::Unified => match self.unified.get(row as usize) {
                Some(UnifiedRow::Equal { new, .. } | UnifiedRow::Added { line: new, .. }) => {
                    Cow::Borrowed(self.diff.new.line(*new))
                }
                Some(UnifiedRow::Removed { line, .. }) => Cow::Borrowed(self.diff.old.line(*line)),
                Some(UnifiedRow::Fold { segment, len }) => {
                    let (_, new) = self.fold_starts(*segment);
                    Cow::Owned(lines(&self.diff.new, new, *len))
                }
                None => Cow::Borrowed(""),
            },
        }
    }

    /// Whether row `row` of `pane` is a fold, which is selected whole or not at all.
    pub fn is_fold(&self, pane: Pane, row: u32) -> bool {
        match pane {
            Pane::Old | Pane::New => matches!(
                self.layout.row_content(pane.is_old(), row),
                Some(RowContent::Fold { .. })
            ),
            Pane::Unified => matches!(
                self.unified.get(row as usize),
                Some(UnifiedRow::Fold { .. })
            ),
        }
    }

    /// Everything in `pane`.
    pub fn all(&self, pane: Pane) -> Option<DiffSelection> {
        let last = self.count(pane).checked_sub(1)?;
        Some(DiffSelection {
            pane,
            range: TextSelection::new(
                Place::new(0, 0),
                Place::new(last, self.text(pane, last).len()),
            ),
        })
    }

    pub fn selected_text(&self, selection: &DiffSelection) -> String {
        selection.range.text(|row| self.text(selection.pane, row))
    }

    fn fold_starts(&self, segment: u32) -> (u32, u32) {
        match self.layout.segments[segment as usize] {
            Segment::Fold { old, new, .. } => (old, new),
            other => panic!("a folded row stands for a fold, not {other:?}"),
        }
    }
}

/// Lines `first..first + len` of `side`, joined by line breaks.
fn lines(side: &Side, first: u32, len: u32) -> String {
    (first..first + len)
        .map(|line| side.line(line))
        .collect::<Vec<_>>()
        .join("\n")
}
