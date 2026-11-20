pub mod conflicts;
pub mod view;

use std::ops::Range;

use anyhow::{Context as _, Result};
use vcs::merge::{Change, ChangeKind, Pick, Stages};

use crate::i18n::{fill, t};
use crate::project::{Notice, OperationContext, Report};

/// The three versions of a conflicted file as text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Versions {
    pub base: String,
    pub ours: String,
    pub theirs: String,
}

/// What became of one side of a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideState {
    Pending,
    /// Its text went into the result.
    Applied,
    /// It was set aside.
    Ignored,
}

/// A change of the merge and the bytes of the result it occupies now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeChange {
    pub change: Change,
    pub result: Range<usize>,
    pub ours: SideState,
    pub theirs: SideState,
    /// The result was changed by hand inside the change.
    pub edited: bool,
}

impl MergeChange {
    pub fn is_conflict(&self) -> bool {
        self.change.kind == ChangeKind::Conflict
    }

    /// Whether the change needs no more choices: it was edited, a side went in (the other may
    /// still be added after it), or both sides were set aside or taken.
    pub fn is_resolved(&self) -> bool {
        self.edited
            || self.ours == SideState::Applied
            || self.theirs == SideState::Applied
            || (self.ours != SideState::Pending && self.theirs != SideState::Pending)
    }

    pub fn side(&self, ours: bool) -> SideState {
        if ours { self.ours } else { self.theirs }
    }

    fn side_mut(&mut self, ours: bool) -> &mut SideState {
        if ours {
            &mut self.ours
        } else {
            &mut self.theirs
        }
    }
}

/// The result of a merge where every change that doesn't conflict is taken and conflicts
/// keep the base, with the changes.
pub fn start(versions: &Versions) -> (String, Vec<MergeChange>) {
    let changes = vcs::merge::changes(&versions.base, &versions.ours, &versions.theirs);
    let picks: Vec<Pick> = changes.iter().map(Change::automatic).collect();
    let (text, ranges) = vcs::merge::merged_with_ranges(
        &versions.base,
        &versions.ours,
        &versions.theirs,
        &changes,
        &picks,
    );
    let changes = changes
        .into_iter()
        .zip(ranges)
        .map(|(change, result)| {
            let side = if change.kind == ChangeKind::Conflict {
                SideState::Pending
            } else {
                SideState::Applied
            };
            MergeChange {
                change,
                result,
                ours: side,
                theirs: side,
                edited: false,
            }
        })
        .collect();
    (text, changes)
}

/// Moves `changes` along with an edit of the result where bytes `old` became `new_len`
/// bytes. Changes the edit falls into grow or shrink with it and, when `by_hand`, count as
/// edited.
pub fn follow_edit(changes: &mut [MergeChange], old: Range<usize>, new_len: usize, by_hand: bool) {
    let delta = new_len as isize - old.len() as isize;
    let shift = |offset: usize| (offset as isize + delta) as usize;
    for change in changes {
        let range = change.result.clone();
        let touches = if old.is_empty() {
            // Typing goes into a change from its first byte up to before its last.
            range.start <= old.start
                && (old.start < range.end || range.is_empty() && old.start == range.start)
        } else {
            old.start < range.end.max(range.start + 1) && old.end > range.start
        };
        if touches {
            change.result = range.start.min(old.start)..shift(range.end.max(old.end));
            if by_hand {
                change.edited = true;
            }
        } else if old.end <= range.start {
            change.result = shift(range.start)..shift(range.end);
        }
    }
}

/// The text change `index` takes when `ours` (or their) side goes into it: that side's
/// lines, after what the result holds when the other side went in first.
pub fn applied_text(
    versions: &Versions,
    changes: &[MergeChange],
    index: usize,
    ours: bool,
    result: &str,
) -> String {
    let change = &changes[index];
    let side = if ours {
        vcs::merge::text_of(&versions.ours, &change.change.ours)
    } else {
        vcs::merge::text_of(&versions.theirs, &change.change.theirs)
    };
    if change.side(!ours) != SideState::Applied || !change.is_conflict() {
        return side.to_owned();
    }
    let current = &result[change.result.clone()];
    let mut joined = current.to_owned();
    if !joined.is_empty() && !joined.ends_with('\n') && !side.is_empty() {
        joined.push_str(if result.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        });
    }
    joined.push_str(side);
    joined
}

/// Marks side `ours` (or theirs) of change `index` as taken or set aside.
pub fn settle(changes: &mut [MergeChange], index: usize, ours: bool, state: SideState) {
    *changes[index].side_mut(ours) = state;
}

/// What a version looks like in the result, with the bytes each change takes there, when the
/// whole file is taken from `ours` (or their) side.
pub fn take_whole(versions: &Versions, changes: &mut [MergeChange], ours: bool) -> String {
    let text = if ours {
        &versions.ours
    } else {
        &versions.theirs
    };
    let spans = vcs::merge::line_spans(text);
    let byte = |line: u32| {
        spans
            .get(line as usize)
            .map_or(text.len(), |span| span.start)
    };
    for change in changes.iter_mut() {
        let lines = if ours {
            &change.change.ours
        } else {
            &change.change.theirs
        };
        change.result = byte(lines.start)..byte(lines.end);
        change.ours = if ours {
            SideState::Applied
        } else {
            SideState::Ignored
        };
        change.theirs = if ours {
            SideState::Ignored
        } else {
            SideState::Applied
        };
        change.edited = false;
    }
    text.clone()
}

/// The text of each version of `path`, from its conflicted stages; `None` when a side has no
/// such file or a version is not text.
pub fn read_versions(repo: &vcs::Repo, path: &str) -> Result<Option<Versions>> {
    let gix = repo.gix();
    let Stages { base, ours, theirs } = vcs::merge::stages(&gix, path)?;
    let (Some(ours), Some(theirs)) = (ours, theirs) else {
        return Ok(None);
    };
    let text = |id: Option<vcs::ObjectId>| -> Result<Option<String>> {
        match id {
            Some(id) => Ok(String::from_utf8(vcs::content::blob(&gix, id)?).ok()),
            None => Ok(Some(String::new())),
        }
    };
    let (Some(base), Some(ours), Some(theirs)) =
        (text(base)?, text(Some(ours))?, text(Some(theirs))?)
    else {
        return Ok(None);
    };
    Ok(Some(Versions { base, ours, theirs }))
}

/// Takes `ours` (or their) side of each of `paths` whole and marks them resolved. A side that
/// deleted a file deletes it.
pub fn accept_side(
    context: &OperationContext,
    repo: usize,
    paths: &[String],
    ours: bool,
) -> Result<Report> {
    let state = &context.repos[repo];
    let gix = state.repo.gix();
    for path in paths {
        let stages = vcs::merge::stages(&gix, path)?;
        let side = if ours { stages.ours } else { stages.theirs };
        if side.is_some() {
            let flag = if ours { "--ours" } else { "--theirs" };
            context.git(repo, |git| {
                git.args(["checkout", flag, "--", path.as_str()])
            })?;
            context.git(repo, |git| git.args(["add", "--", path.as_str()]))?;
        } else {
            context.git(repo, |git| git.args(["rm", "--quiet", "--", path.as_str()]))?;
        }
    }
    Ok(Notice::new(fill(t().conflicts_resolved, &[("count", &paths.len())])).into())
}

/// Writes `text` as the merged `path` and marks it resolved.
pub fn save(context: &OperationContext, repo: usize, path: &str, text: &str) -> Result<Report> {
    let full = context.repos[repo].repo.root().join(path);
    std::fs::write(&full, text).with_context(|| format!("{} can be written", full.display()))?;
    context.git(repo, |git| git.args(["add", "--", path]))?;
    Ok(Notice::new(fill(t().merge_saved, &[("name", &path)])).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn versions() -> Versions {
        Versions {
            base: "a\nb\nc\nd\ne\n".to_owned(),
            ours: "a\nB ours\nc\nd\ne\n".to_owned(),
            theirs: "a\nB theirs\nc\nd\nE\n".to_owned(),
        }
    }

    #[test]
    fn starts_with_what_does_not_conflict_taken() {
        let versions = versions();
        let (text, changes) = start(&versions);
        assert_eq!(text, "a\nb\nc\nd\nE\n");
        assert_eq!(changes.len(), 2);
        assert!(changes[0].is_conflict() && !changes[0].is_resolved());
        assert_eq!(&text[changes[0].result.clone()], "b\n");
        assert!(changes[1].is_resolved());
        assert_eq!(&text[changes[1].result.clone()], "E\n");
    }

    #[test]
    fn taking_both_sides_puts_the_second_after_the_first() {
        let versions = versions();
        let (mut text, mut changes) = start(&versions);
        let replace = |text: &mut String, changes: &mut Vec<MergeChange>, ours: bool| {
            let new = applied_text(&versions, changes, 0, ours, text);
            let old = changes[0].result.clone();
            text.replace_range(old.clone(), &new);
            follow_edit(changes, old, new.len(), false);
            settle(changes, 0, ours, SideState::Applied);
        };
        replace(&mut text, &mut changes, false);
        assert_eq!(text, "a\nB theirs\nc\nd\nE\n");
        replace(&mut text, &mut changes, true);
        assert_eq!(text, "a\nB theirs\nB ours\nc\nd\nE\n");
        assert!(changes[0].is_resolved());
        assert_eq!(&text[changes[1].result.clone()], "E\n");
    }

    #[test]
    fn typing_inside_a_change_resolves_it_and_typing_before_moves_it() {
        let versions = versions();
        let (_, mut changes) = start(&versions);
        follow_edit(&mut changes, 0..0, 3, true);
        assert_eq!(changes[0].result, 5..7);
        assert!(!changes[0].edited);
        follow_edit(&mut changes, 5..5, 2, true);
        assert_eq!(changes[0].result, 5..9);
        assert!(changes[0].edited && changes[0].is_resolved());
        assert!(!changes[1].edited);
    }

    #[test]
    fn taking_a_whole_side_lines_up_every_change_with_it() {
        let versions = versions();
        let (_, mut changes) = start(&versions);
        let text = take_whole(&versions, &mut changes, true);
        assert_eq!(text, versions.ours);
        assert_eq!(&text[changes[0].result.clone()], "B ours\n");
        assert!(changes.iter().all(MergeChange::is_resolved));
    }
}
