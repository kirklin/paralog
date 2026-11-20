use std::ops::Range;

use anyhow::{Context as _, Result};
use bstr::ByteSlice;
use gix::ObjectId;

use crate::diff::{self, DiffOptions, Hunk, Whitespace};

/// How the two sides of a three-way merge changed one stretch of the common base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    /// Only our side changed the lines.
    Ours,
    /// Only their side changed the lines.
    Theirs,
    /// Both sides made the same change.
    Both,
    /// Both sides changed the lines, differently.
    Conflict,
}

/// A stretch where at least one side differs from the common base, as line ranges of each
/// version. Lines count from 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub kind: ChangeKind,
    pub base: Range<u32>,
    pub ours: Range<u32>,
    pub theirs: Range<u32>,
}

/// The text one change ends with in a merge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Base,
    Ours,
    Theirs,
    OursThenTheirs,
    TheirsThenOurs,
}

impl Change {
    /// What the change takes when merged without asking: the side that changed, or the base
    /// for a conflict.
    pub fn automatic(&self) -> Pick {
        match self.kind {
            ChangeKind::Ours | ChangeKind::Both => Pick::Ours,
            ChangeKind::Theirs => Pick::Theirs,
            ChangeKind::Conflict => Pick::Base,
        }
    }
}

/// Each line of `text` with its line break, so lines put together read as the original.
pub fn line_spans(text: &str) -> Vec<Range<usize>> {
    let ranges = diff::line_ranges(text);
    let mut spans = Vec::with_capacity(ranges.len());
    for (index, range) in ranges.iter().enumerate() {
        let end = ranges.get(index + 1).map_or(text.len(), |next| next.start);
        spans.push(range.start..end);
    }
    spans
}

/// The text of lines `lines` of `text`, whose lines are `spans`.
fn slice<'a>(text: &'a str, spans: &[Range<usize>], lines: &Range<u32>) -> &'a str {
    if lines.is_empty() {
        return "";
    }
    let start = spans[lines.start as usize].start;
    let end = spans[lines.end as usize - 1].end;
    &text[start..end]
}

/// The changes of merging `ours` and `theirs`, two versions of `base`, in order. Changes
/// that overlap or touch form one stretch, as Git counts them.
pub fn changes(base: &str, ours: &str, theirs: &str) -> Vec<Change> {
    let options = DiffOptions {
        whitespace: Whitespace::Exact,
        ignore_blank_lines: false,
        words: false,
    };
    let ours_hunks = diff::diff(base, ours, options);
    let theirs_hunks = diff::diff(base, theirs, options);
    let ours_lines = diff::line_ranges(ours);
    let theirs_lines = diff::line_ranges(theirs);
    let lines_of = |text: &str, ranges: &[Range<usize>], lines: &Range<u32>| -> Vec<String> {
        lines
            .clone()
            .map(|line| text[ranges[line as usize].clone()].to_owned())
            .collect()
    };

    let mut changes = Vec::new();
    let (mut a, mut b) = (0usize, 0usize);
    let (mut delta_a, mut delta_b) = (0i64, 0i64);
    let length = |hunk: &Hunk| hunk.new.len() as i64 - hunk.old.len() as i64;
    loop {
        let start = match (ours_hunks.get(a), theirs_hunks.get(b)) {
            (None, None) => break,
            (Some(hunk), None) | (None, Some(hunk)) => hunk.old.start,
            (Some(first), Some(second)) => first.old.start.min(second.old.start),
        };
        let (a_begin, b_begin) = (a, b);
        let (a_before, b_before) = (delta_a, delta_b);
        let mut end = start;
        loop {
            let mut grew = false;
            if let Some(hunk) = ours_hunks.get(a)
                && hunk.old.start <= end
            {
                end = end.max(hunk.old.end);
                delta_a += length(hunk);
                a += 1;
                grew = true;
            }
            if let Some(hunk) = theirs_hunks.get(b)
                && hunk.old.start <= end
            {
                end = end.max(hunk.old.end);
                delta_b += length(hunk);
                b += 1;
                grew = true;
            }
            if !grew {
                break;
            }
        }
        let shift = |line: u32, delta: i64| (line as i64 + delta) as u32;
        let ours_range = shift(start, a_before)..shift(end, delta_a);
        let theirs_range = shift(start, b_before)..shift(end, delta_b);
        let kind = match (a > a_begin, b > b_begin) {
            (true, false) => ChangeKind::Ours,
            (false, true) => ChangeKind::Theirs,
            _ if lines_of(ours, &ours_lines, &ours_range)
                == lines_of(theirs, &theirs_lines, &theirs_range) =>
            {
                ChangeKind::Both
            }
            _ => ChangeKind::Conflict,
        };
        changes.push(Change {
            kind,
            base: start..end,
            ours: ours_range,
            theirs: theirs_range,
        });
    }
    changes
}

/// The text of `base` with each of `changes` replaced by what `picks` chooses for it.
pub fn merged(base: &str, ours: &str, theirs: &str, changes: &[Change], picks: &[Pick]) -> String {
    merged_with_ranges(base, ours, theirs, changes, picks).0
}

/// The text of a version for lines `lines`, with their line breaks.
pub fn text_of<'a>(text: &'a str, lines: &Range<u32>) -> &'a str {
    slice(text, &line_spans(text), lines)
}

/// [`merged`], with the bytes of the result each change ends up as.
pub fn merged_with_ranges(
    base: &str,
    ours: &str,
    theirs: &str,
    changes: &[Change],
    picks: &[Pick],
) -> (String, Vec<Range<usize>>) {
    let base_spans = line_spans(base);
    let ours_spans = line_spans(ours);
    let theirs_spans = line_spans(theirs);
    let line_break = if base.contains("\r\n") || ours.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut result = String::with_capacity(base.len().max(ours.len()));
    // Only the last line of a version may lack a break; text after it starts a new line.
    let push = |result: &mut String, piece: &str| {
        if piece.is_empty() {
            return;
        }
        if !result.is_empty() && !result.ends_with('\n') {
            result.push_str(line_break);
        }
        result.push_str(piece);
    };
    let mut ranges = Vec::with_capacity(changes.len());
    let mut line = 0u32;
    for (change, pick) in changes.iter().zip(picks) {
        push(
            &mut result,
            slice(base, &base_spans, &(line..change.base.start)),
        );
        let base_part = slice(base, &base_spans, &change.base);
        let ours_part = slice(ours, &ours_spans, &change.ours);
        let theirs_part = slice(theirs, &theirs_spans, &change.theirs);
        let pieces: &[&str] = match pick {
            Pick::Base => &[base_part],
            Pick::Ours => &[ours_part],
            Pick::Theirs => &[theirs_part],
            Pick::OursThenTheirs => &[ours_part, theirs_part],
            Pick::TheirsThenOurs => &[theirs_part, ours_part],
        };
        let mut start = None;
        for piece in pieces {
            if piece.is_empty() {
                continue;
            }
            if !result.is_empty() && !result.ends_with('\n') {
                result.push_str(line_break);
            }
            start.get_or_insert(result.len());
            result.push_str(piece);
        }
        let start = start.unwrap_or(result.len());
        ranges.push(start..result.len());
        line = change.base.end;
    }
    push(
        &mut result,
        slice(base, &base_spans, &(line..base_spans.len() as u32)),
    );
    (result, ranges)
}

/// The versions of a file that a merge stopped at, from the index: the common base, ours
/// and theirs. A side is `None` when it has no such file, as when one side deleted it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stages {
    pub base: Option<ObjectId>,
    pub ours: Option<ObjectId>,
    pub theirs: Option<ObjectId>,
}

/// The commit whose changes the operation stopped halfway in `repo` brings in: the one
/// merged, cherry-picked, reverted or replayed by a rebase.
pub fn incoming_commit(repo: &gix::Repository) -> Result<Option<ObjectId>> {
    for name in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "REBASE_HEAD",
    ] {
        if repo.git_dir().join(name).is_file() {
            let id = repo
                .rev_parse_single(name)
                .with_context(|| format!("{name} can be read"))?;
            return Ok(Some(id.detach()));
        }
    }
    Ok(None)
}

/// The conflicted versions of `path` in the index of `repo`.
pub fn stages(repo: &gix::Repository, path: &str) -> Result<Stages> {
    use gix::index::entry::Stage;

    let index = repo.index_or_empty().context("the index can be read")?;
    let path = path.as_bytes().as_bstr();
    let id = |stage: Stage| {
        index
            .entry_by_path_and_stage(path, stage)
            .map(|entry| entry.id)
    };
    Ok(Stages {
        base: id(Stage::Base),
        ours: id(Stage::Ours),
        theirs: id(Stage::Theirs),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";

    fn kinds(changes: &[Change]) -> Vec<(ChangeKind, Range<u32>)> {
        changes
            .iter()
            .map(|change| (change.kind, change.base.clone()))
            .collect()
    }

    #[test]
    fn separate_changes_merge_without_conflict() {
        let ours = "ONE\ntwo\nthree\nfour\nfive\nsix\nseven\n";
        let theirs = "one\ntwo\nthree\nfour\nfive\nsix\nSEVEN\neight\n";
        let changes = changes(BASE, ours, theirs);
        assert_eq!(
            kinds(&changes),
            [(ChangeKind::Ours, 0..1), (ChangeKind::Theirs, 6..7)]
        );
        assert_eq!(changes[1].theirs, 6..8);
        let picks: Vec<Pick> = changes.iter().map(Change::automatic).collect();
        assert_eq!(
            merged(BASE, ours, theirs, &changes, &picks),
            "ONE\ntwo\nthree\nfour\nfive\nsix\nSEVEN\neight\n"
        );
    }

    #[test]
    fn changes_to_the_same_or_touching_lines_conflict() {
        let ours = "one\ntwo\nTHREE\nfour\nfive\nsix\nseven\n";
        let theirs = "one\ntwo\nthree\nFOUR\nfive\nsix\nseven\n";
        assert_eq!(
            kinds(&changes(BASE, ours, theirs)),
            [(ChangeKind::Conflict, 2..4)]
        );
        let same = "one\ntwo\n3\nfour\nfive\nsix\nseven\n";
        assert_eq!(
            kinds(&changes(BASE, same, same)),
            [(ChangeKind::Both, 2..3)]
        );
    }

    #[test]
    fn a_conflict_keeps_the_base_until_picked_and_takes_either_or_both_sides() {
        let ours = "one\ntwo\nours\nfour\nfive\nsix\nseven\n";
        let theirs = "one\ntwo\ntheirs\nfour\nfive\nsix\nseven\n";
        let changes = changes(BASE, ours, theirs);
        let merge = |pick: Pick| merged(BASE, ours, theirs, &changes, &[pick]);
        assert_eq!(merge(Pick::Base), BASE);
        assert_eq!(merge(Pick::Ours), ours);
        assert_eq!(
            merge(Pick::TheirsThenOurs),
            "one\ntwo\ntheirs\nours\nfour\nfive\nsix\nseven\n"
        );
        let (text, ranges) =
            merged_with_ranges(BASE, ours, theirs, &changes, &[Pick::TheirsThenOurs]);
        assert_eq!(&text[ranges[0].clone()], "theirs\nours\n");
        assert_eq!(text_of(ours, &changes[0].ours), "ours\n");
    }

    #[test]
    fn insertions_at_the_end_without_a_final_break_keep_lines_apart() {
        let base = "one\ntwo";
        let ours = "one\ntwo\nours";
        let theirs = "one\ntwo\ntheirs";
        let changes = changes(base, ours, theirs);
        assert_eq!(kinds(&changes), [(ChangeKind::Conflict, 2..2)]);
        assert_eq!(
            merged(base, ours, theirs, &changes, &[Pick::OursThenTheirs]),
            "one\ntwo\nours\ntheirs"
        );
    }

    #[test]
    fn spans_keep_each_line_break() {
        assert_eq!(line_spans("a\r\nb\nc"), [0..3, 3..5, 5..6]);
    }
}
