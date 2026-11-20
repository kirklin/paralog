mod support;

use std::sync::atomic::AtomicBool;

use support::TestRepo;
use vcs::changes::ChangeKind;
use vcs::file_history::{Revision, file_history};
use vcs::history::CommitStore;
use vcs::{ObjectId, Repo};

fn id(hex: &str) -> ObjectId {
    ObjectId::from_hex(hex.as_bytes()).expect("git prints valid ids")
}

fn history(repo: &TestRepo, path: &str) -> Vec<Revision> {
    let opened = Repo::open(repo.path()).unwrap();
    let head = id(&repo.git(&["rev-parse", "HEAD"]));
    let mut store = CommitStore::default();
    store
        .load(&opened, &[head], &AtomicBool::new(false), |_| {})
        .unwrap()
        .unwrap();
    file_history(&opened, &store, head, path, &AtomicBool::new(false))
        .unwrap()
        .unwrap()
}

fn summary(revisions: &[Revision]) -> Vec<(ObjectId, ChangeKind, String, Option<String>)> {
    revisions
        .iter()
        .map(|revision| {
            (
                revision.commit,
                revision.kind,
                revision.path.clone(),
                revision.old_path.clone(),
            )
        })
        .collect()
}

#[test]
fn lists_the_commits_that_changed_a_file_across_its_renames() {
    let repo = TestRepo::new();
    let added = repo.commit_file("docs/plan.md", "# Plan\n\n- first\n", "docs: add the plan");
    repo.commit_file("src/main.rs", "fn main() {}\n", "feat: add the entry");
    let extended = repo.commit_file(
        "docs/plan.md",
        "# Plan\n\n- first\n- second\n",
        "docs: extend the plan",
    );
    repo.git(&["mv", "docs/plan.md", "docs/roadmap.md"]);
    let renamed = repo.commit("docs: call the plan a roadmap");
    let edited = repo.commit_file(
        "docs/roadmap.md",
        "# Roadmap\n\n- first\n- second\n",
        "docs: retitle the roadmap",
    );

    let revisions = history(&repo, "docs/roadmap.md");
    assert_eq!(
        summary(&revisions),
        [
            (
                id(&edited),
                ChangeKind::Modified,
                "docs/roadmap.md".into(),
                None
            ),
            (
                id(&renamed),
                ChangeKind::Renamed,
                "docs/roadmap.md".into(),
                Some("docs/plan.md".into())
            ),
            (
                id(&extended),
                ChangeKind::Modified,
                "docs/plan.md".into(),
                None
            ),
            (id(&added), ChangeKind::Added, "docs/plan.md".into(), None),
        ]
    );
    assert!(revisions[3].old.is_none());
    assert_eq!(
        revisions[1].old, revisions[2].new,
        "the rename keeps the content"
    );
}

#[test]
fn a_merge_counts_only_when_it_changed_the_file_itself() {
    let repo = TestRepo::new();
    let added = repo.commit_file("notes.txt", "one\ntwo\n", "docs: start the notes");
    repo.git(&["switch", "-q", "-c", "topic"]);
    let topic = repo.commit_file("notes.txt", "one\ntwo\nthree\n", "docs: add a third line");
    repo.git(&["switch", "-q", "main"]);
    repo.commit_file("other.txt", "elsewhere\n", "docs: write elsewhere");
    repo.tick();
    repo.git(&["merge", "-q", "--no-ff", "topic", "-m", "merge topic"]);

    let revisions = history(&repo, "notes.txt");
    assert_eq!(
        revisions
            .iter()
            .map(|revision| revision.commit)
            .collect::<Vec<_>>(),
        [id(&topic), id(&added)],
        "the merge took the topic's file as it was"
    );

    repo.git(&["switch", "-q", "-c", "clash", &added]);
    repo.commit_file("notes.txt", "one\nTWO\n", "docs: shout the second line");
    repo.git(&["switch", "-q", "main"]);
    repo.commit_file(
        "notes.txt",
        "one\ntwo\nthree\nfour\n",
        "docs: add a fourth line",
    );
    repo.tick();
    repo.git_stopping(&["merge", "clash", "-m", "merge clash"]);
    repo.write("notes.txt", "one\nTWO\nthree\nfour\n");
    let resolved = repo.commit("merge clash");

    let revisions = history(&repo, "notes.txt");
    assert_eq!(
        revisions[0].commit,
        id(&resolved),
        "the merge resolved a conflict"
    );
    assert_eq!(revisions[0].kind, ChangeKind::Modified);
}

#[test]
fn leaves_out_changes_a_merge_did_not_keep_as_git_does() {
    let repo = TestRepo::new();
    let added = repo.commit_file("notes.txt", "one\n", "docs: start the notes");
    repo.git(&["switch", "-q", "-c", "side"]);
    repo.commit_file("notes.txt", "one\nside\n", "docs: a side note");
    repo.git(&["switch", "-q", "-c", "kept", "main"]);
    let kept = repo.commit_file("notes.txt", "one\nkept\n", "docs: a note that stays");
    repo.git(&["switch", "-q", "main"]);
    repo.commit_file("other.txt", "other\n", "docs: write elsewhere");
    repo.tick();
    repo.git(&[
        "merge",
        "-q",
        "-s",
        "ours",
        "side",
        "-m",
        "merge side keeping ours",
    ]);
    repo.tick();
    repo.git(&["merge", "-q", "--no-ff", "kept", "-m", "merge kept"]);

    let by_git: Vec<ObjectId> = repo
        .git(&["log", "--format=%H", "--", "notes.txt"])
        .lines()
        .map(id)
        .collect();
    assert_eq!(by_git, [id(&kept), id(&added)]);
    let revisions = history(&repo, "notes.txt");
    assert_eq!(
        revisions
            .iter()
            .map(|revision| revision.commit)
            .collect::<Vec<_>>(),
        by_git
    );
}

#[test]
fn stops_when_asked() {
    let repo = TestRepo::new();
    repo.commit_file("notes.txt", "one\n", "docs: start the notes");
    let opened = Repo::open(repo.path()).unwrap();
    let head = id(&repo.git(&["rev-parse", "HEAD"]));
    let mut store = CommitStore::default();
    store
        .load(&opened, &[head], &AtomicBool::new(false), |_| {})
        .unwrap()
        .unwrap();
    let cancelled = file_history(&opened, &store, head, "notes.txt", &AtomicBool::new(true));
    assert!(cancelled.unwrap().is_none());
}
