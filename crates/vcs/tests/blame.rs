mod support;

use support::TestRepo;
use vcs::blame::{self, LineSource};
use vcs::{ObjectId, Repo};

fn id(hex: &str) -> ObjectId {
    ObjectId::from_hex(hex.as_bytes()).expect("git prints valid ids")
}

fn commits(sources: &[LineSource]) -> Vec<Option<ObjectId>> {
    sources.iter().map(|source| source.commit).collect()
}

#[test]
fn names_the_commit_of_every_line() {
    let repo = TestRepo::new();
    let first = repo.commit_file("notes.txt", "one\ntwo\nthree\n", "docs: start the notes");
    let second = repo.commit_file(
        "notes.txt",
        "one\nTWO\nthree\n",
        "docs: shout the second line",
    );
    let opened = Repo::open(repo.path()).unwrap();

    let blamed = blame::of_commit(&opened.gix(), id(&second), "notes.txt").unwrap();
    assert_eq!(blamed.text, b"one\nTWO\nthree\n");
    assert_eq!(
        commits(&blamed.lines),
        [Some(id(&first)), Some(id(&second)), Some(id(&first))]
    );
    assert_eq!(blamed.lines[2].line, 2);

    let older = blame::of_commit(&opened.gix(), id(&first), "notes.txt").unwrap();
    assert_eq!(commits(&older.lines), [Some(id(&first)); 3]);
}

#[test]
fn lines_changed_in_the_working_tree_are_not_committed_yet() {
    let repo = TestRepo::new();
    let first = repo.commit_file("notes.txt", "one\ntwo\n", "docs: start the notes");
    repo.write("notes.txt", "zero\none\ntwo\n");
    let opened = Repo::open(repo.path()).unwrap();

    let blamed =
        blame::of_worktree(&opened.gix(), opened.root(), Some(id(&first)), "notes.txt").unwrap();
    assert_eq!(
        commits(&blamed.lines),
        [None, Some(id(&first)), Some(id(&first))]
    );
    assert_eq!(blamed.lines[1].line, 0, "line 2 was line 1 in the commit");
}

#[test]
fn a_file_with_windows_line_endings_is_blamed_as_git_stores_it() {
    let repo = TestRepo::new();
    repo.git(&["config", "core.autocrlf", "true"]);
    let first = repo.commit_file("notes.txt", "one\r\ntwo\r\n", "docs: start the notes");
    repo.write("notes.txt", "one\r\ntwo\r\nthree\r\n");
    let opened = Repo::open(repo.path()).unwrap();

    let blamed =
        blame::of_worktree(&opened.gix(), opened.root(), Some(id(&first)), "notes.txt").unwrap();
    assert_eq!(blamed.text, b"one\ntwo\nthree\n");
    assert_eq!(
        commits(&blamed.lines),
        [Some(id(&first)), Some(id(&first)), None]
    );
}

#[test]
fn follows_lines_to_where_the_file_was_named_before() {
    let repo = TestRepo::new();
    let first = repo.commit_file(
        "old.txt",
        "alpha\nbeta\ngamma\ndelta\n",
        "docs: add the list",
    );
    repo.git(&["mv", "old.txt", "new.txt"]);
    let renamed = repo.commit("docs: rename the list");
    let opened = Repo::open(repo.path()).unwrap();

    let blamed = blame::of_commit(&opened.gix(), id(&renamed), "new.txt").unwrap();
    assert!(
        blamed
            .lines
            .iter()
            .all(|line| line.commit == Some(id(&first)) && line.path.as_deref() == Some("old.txt"))
    );
}

#[test]
fn a_branch_without_commits_has_nothing_committed() {
    let repo = TestRepo::new();
    repo.write("notes.txt", "one\ntwo\n");
    let opened = Repo::open(repo.path()).unwrap();
    let blamed = blame::of_worktree(&opened.gix(), opened.root(), None, "notes.txt").unwrap();
    assert_eq!(commits(&blamed.lines), [None, None]);
}
