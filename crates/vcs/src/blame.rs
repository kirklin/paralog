use std::borrow::Cow;
use std::path::Path;

use anyhow::{Context as _, Result};
use bstr::ByteSlice;
use gix::ObjectId;
use gix::blame::{BlameRanges, Start};

/// Where each line of a file came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blame {
    /// The file blamed, as Git stores it.
    pub text: Vec<u8>,
    /// For each line of the file, where it came from.
    pub lines: Vec<LineSource>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineSource {
    /// The commit that brought the line in; `None` for a line not committed yet.
    pub commit: Option<ObjectId>,
    /// The line's number in that commit's version of the file, from zero.
    pub line: u32,
    /// The file's path in that commit, when it was named differently there.
    pub path: Option<String>,
}

/// Blames the file at `path` as commit `commit` has it.
pub fn of_commit(repo: &gix::Repository, commit: ObjectId, path: &str) -> Result<Blame> {
    run(repo, Start::Commit(commit), path)
}

/// Blames the file at `path` in the working tree whose root is `root`, starting from commit
/// `head`, or from nothing when the branch has no commit yet: lines that differ from `head`
/// are not committed yet.
pub fn of_worktree(
    repo: &gix::Repository,
    root: &Path,
    head: Option<ObjectId>,
    path: &str,
) -> Result<Blame> {
    let contents = stored_form(repo, root, path)?;
    let Some(head) = head else {
        let count = contents.lines_with_terminator().count() as u32;
        return Ok(Blame {
            text: contents,
            lines: (0..count)
                .map(|line| LineSource {
                    commit: None,
                    line,
                    path: None,
                })
                .collect(),
        });
    };
    run(
        repo,
        Start::Contents {
            first_suspect: head,
            contents: Cow::Owned(contents),
        },
        path,
    )
}

/// The working tree's file at `path` the way Git would store it, with the repository's
/// filters, such as line ending conversion, applied.
fn stored_form(repo: &gix::Repository, root: &Path, path: &str) -> Result<Vec<u8>> {
    let file =
        std::fs::File::open(root.join(path)).with_context(|| format!("{path} can be opened"))?;
    let (mut pipeline, index) = repo
        .filter_pipeline(None)
        .context("the filters of the repository can be read")?;
    let mut converted = pipeline
        .convert_to_git(file, Path::new(path), &index)
        .with_context(|| format!("{path} can be converted the way Git stores it"))?;
    let mut contents = Vec::new();
    std::io::Read::read_to_end(&mut converted, &mut contents)
        .with_context(|| format!("{path} can be read"))?;
    Ok(contents)
}

fn run(repo: &gix::Repository, start: Start<'_>, path: &str) -> Result<Blame> {
    let cache = repo
        .commit_graph_if_enabled()
        .context("the commit-graph file can be read")?;
    let mut resources = repo
        .diff_resource_cache_for_tree_diff()
        .context("files can be compared")?;
    let options = gix::blame::Options {
        diff_algorithm: repo
            .diff_algorithm()
            .context("the diff algorithm can be read")?,
        ranges: BlameRanges::default(),
        since: None,
        rewrites: Some(gix::diff::Rewrites::default()),
        debug_track_path: false,
    };
    let outcome = gix::blame::file(
        &repo.objects,
        start,
        cache,
        &mut resources,
        path.as_bytes().as_bstr(),
        options,
    )
    .with_context(|| format!("{path} can be blamed"))?;
    let count = outcome
        .entries
        .iter()
        .map(|entry| entry.start_in_blamed_file + entry.len.get())
        .max()
        .unwrap_or(0);
    let mut lines: Vec<Option<LineSource>> = vec![None; count as usize];
    for entry in &outcome.entries {
        let path = entry
            .source_file_name
            .as_ref()
            .map(|name| name.to_str_lossy().into_owned());
        for offset in 0..entry.len.get() {
            lines[(entry.start_in_blamed_file + offset) as usize] = Some(LineSource {
                commit: (!entry.commit_id.is_null()).then_some(entry.commit_id),
                line: entry.start_in_source_file + offset,
                path: path.clone(),
            });
        }
    }
    let lines = lines
        .into_iter()
        .enumerate()
        .map(|(line, source)| {
            source.with_context(|| format!("line {} of {path} was blamed", line + 1))
        })
        .collect::<Result<_>>()?;
    Ok(Blame {
        text: outcome.blob,
        lines,
    })
}
