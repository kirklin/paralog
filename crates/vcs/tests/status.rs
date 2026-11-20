mod support;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use support::TestRepo;
use vcs::status::{self, LocalChange, StageChange, Status, StatusKind};
use vcs::{ObjectId, Repo};

fn read(repo: &TestRepo, with_ignored: bool) -> Status {
    let opened = Repo::open(repo.path()).unwrap();
    status::read(&opened, with_ignored, Arc::new(AtomicBool::new(false))).unwrap()
}

fn summary(changes: &[LocalChange]) -> Vec<(StatusKind, &str, Option<&str>, bool, bool)> {
    changes
        .iter()
        .map(|change| {
            (
                change.kind,
                change.path.as_str(),
                change.old_path.as_deref(),
                change.staged,
                change.unstaged,
            )
        })
        .collect()
}

fn blob(repo: &TestRepo, spec: &str) -> ObjectId {
    ObjectId::from_hex(repo.git(&["rev-parse", spec]).as_bytes()).unwrap()
}

#[test]
fn a_clean_repository_has_no_changes() {
    let repo = TestRepo::new();
    repo.write("README.md", "hello\n");
    repo.commit("first");
    assert_eq!(read(&repo, true), Status::default());
}

#[test]
fn combines_the_index_and_the_working_tree_against_head() {
    let repo = TestRepo::new();
    repo.write("edited.txt", "one\n");
    repo.write("staged.txt", "one\n");
    repo.write("removed.txt", "one\n");
    repo.write("staged-removal.txt", "one\n");
    repo.write(
        "old/name.rs",
        "fn moved() {\n    let first = 1;\n    let second = 2;\n    let third = 3;\n}\n",
    );
    repo.write("unstaged-then-gone.txt", "one\n");
    repo.write("untracked-again.txt", "one\n");
    repo.commit("first");

    repo.write("edited.txt", "one\ntwo\n");
    repo.write("staged.txt", "one\ntwo\n");
    repo.git(&["add", "staged.txt"]);
    repo.write("staged.txt", "one\ntwo\nthree\n");
    std::fs::remove_file(repo.file("removed.txt")).unwrap();
    repo.git(&["rm", "-q", "staged-removal.txt"]);
    std::fs::create_dir_all(repo.file("new")).unwrap();
    repo.git(&["mv", "old/name.rs", "new/name.rs"]);
    repo.write(
        "new/name.rs",
        "fn moved() {\n    let first = 1;\n    let second = 2;\n    let third = 3;\n}\n// moved\n",
    );
    repo.write("added.txt", "new\n");
    repo.git(&["add", "added.txt"]);
    repo.write("intent.txt", "later\n");
    repo.git(&["add", "-N", "intent.txt"]);
    repo.write("added-then-gone.txt", "short lived\n");
    repo.git(&["add", "added-then-gone.txt"]);
    std::fs::remove_file(repo.file("added-then-gone.txt")).unwrap();
    repo.git(&["rm", "-q", "--cached", "untracked-again.txt"]);
    repo.write("notes/todo.md", "- write tests\n");
    repo.write("notes/ideas/one.md", "idea\n");

    let status = read(&repo, false);
    assert_eq!(
        summary(&status.changes),
        [
            (StatusKind::Added, "added.txt", None, true, false),
            (StatusKind::Modified, "edited.txt", None, false, true),
            (StatusKind::Added, "intent.txt", None, false, true),
            (
                StatusKind::Renamed,
                "new/name.rs",
                Some("old/name.rs"),
                true,
                true
            ),
            (StatusKind::Deleted, "removed.txt", None, false, true),
            (StatusKind::Deleted, "staged-removal.txt", None, true, false),
            (StatusKind::Modified, "staged.txt", None, true, true),
            (
                StatusKind::Deleted,
                "untracked-again.txt",
                None,
                true,
                false
            ),
        ]
    );
    assert_eq!(
        status.untracked,
        ["notes/ideas/one.md", "notes/todo.md", "untracked-again.txt"]
    );
    assert!(status.ignored.is_empty());

    let head_of = |path: &str| {
        status
            .changes
            .iter()
            .find(|change| change.path == path)
            .and_then(|change| change.head)
            .map(|version| version.id)
    };
    assert_eq!(head_of("edited.txt"), Some(blob(&repo, "HEAD:edited.txt")));
    assert_eq!(head_of("staged.txt"), Some(blob(&repo, "HEAD:staged.txt")));
    assert_eq!(
        head_of("new/name.rs"),
        Some(blob(&repo, "HEAD:old/name.rs"))
    );
    assert_eq!(
        head_of("removed.txt"),
        Some(blob(&repo, "HEAD:removed.txt"))
    );
    assert_eq!(head_of("added.txt"), None);

    let stage = |changes: &[StageChange]| -> Vec<(StatusKind, String, Option<String>)> {
        changes
            .iter()
            .map(|change| (change.kind, change.path.clone(), change.old_path.clone()))
            .collect()
    };
    let owned =
        |kind, path: &str, old: Option<&str>| (kind, path.to_owned(), old.map(str::to_owned));
    assert_eq!(
        stage(&status.staged),
        [
            owned(StatusKind::Added, "added-then-gone.txt", None),
            owned(StatusKind::Added, "added.txt", None),
            owned(StatusKind::Renamed, "new/name.rs", Some("old/name.rs")),
            owned(StatusKind::Deleted, "staged-removal.txt", None),
            owned(StatusKind::Modified, "staged.txt", None),
            owned(StatusKind::Deleted, "untracked-again.txt", None),
        ]
    );
    assert_eq!(
        stage(&status.unstaged),
        [
            owned(StatusKind::Deleted, "added-then-gone.txt", None),
            owned(StatusKind::Modified, "edited.txt", None),
            owned(StatusKind::Added, "intent.txt", None),
            owned(StatusKind::Modified, "new/name.rs", None),
            owned(StatusKind::Deleted, "removed.txt", None),
            owned(StatusKind::Modified, "staged.txt", None),
        ]
    );
    let staged_of = |path: &str| {
        let change = status
            .staged
            .iter()
            .find(|change| change.path == path)
            .unwrap();
        (
            change.base.map(|version| version.id),
            change.staged.map(|version| version.id),
        )
    };
    assert_eq!(
        staged_of("staged.txt"),
        (
            Some(blob(&repo, "HEAD:staged.txt")),
            Some(blob(&repo, ":staged.txt"))
        )
    );
    assert_eq!(
        staged_of("new/name.rs"),
        (
            Some(blob(&repo, "HEAD:old/name.rs")),
            Some(blob(&repo, ":new/name.rs"))
        )
    );
    assert_eq!(
        staged_of("staged-removal.txt"),
        (Some(blob(&repo, "HEAD:staged-removal.txt")), None)
    );
    let unstaged_base = |path: &str| {
        status
            .unstaged
            .iter()
            .find(|change| change.path == path)
            .and_then(|change| change.base)
            .map(|version| version.id)
    };
    assert_eq!(
        unstaged_base("staged.txt"),
        Some(blob(&repo, ":staged.txt")),
        "unstaged changes start from the index"
    );
    assert_eq!(unstaged_base("intent.txt"), None);
}

#[test]
fn lists_ignored_files_and_folders_only_when_asked() {
    let repo = TestRepo::new();
    repo.write(".gitignore", "build/\n*.log\n");
    repo.commit("first");
    repo.write("build/out/app", "binary\n");
    repo.write("debug.log", "trace\n");
    repo.write("src/lib.rs", "pub fn new() {}\n");

    let without = read(&repo, false);
    assert!(without.ignored.is_empty());
    assert_eq!(without.untracked, ["src/lib.rs"]);
    let with = read(&repo, true);
    assert_eq!(with.ignored, ["build/", "debug.log"]);
    assert_eq!(with.untracked, ["src/lib.rs"]);
}

#[test]
fn changes_to_ignored_paths_are_not_relevant_unless_tracked() {
    let repo = TestRepo::new();
    repo.write(".gitignore", "build/\n*.log\n");
    repo.write("kept.log", "tracked despite the rule\n");
    repo.git(&["add", "-f", "kept.log"]);
    repo.commit("first");
    repo.write("build/out/app", "binary\n");
    let opened = Repo::open(repo.path()).unwrap();
    let relevant = |paths: &[&str]| {
        let paths: Vec<String> = paths.iter().map(|path| path.to_string()).collect();
        status::any_relevant(&opened, &paths).unwrap()
    };
    assert!(!relevant(&["build/out/app", "build", "debug.log"]));
    assert!(relevant(&["kept.log"]));
    assert!(relevant(&["build/out/app", "src/lib.rs"]));
    assert!(relevant(&[".gitignore"]));
}

#[test]
fn a_repository_without_commits_lists_what_is_staged_as_added() {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.write("b.txt", "b\n");
    repo.git(&["add", "a.txt"]);
    let status = read(&repo, false);
    assert_eq!(
        summary(&status.changes),
        [(StatusKind::Added, "a.txt", None, true, false)]
    );
    assert_eq!(status.untracked, ["b.txt"]);
}

#[test]
fn nested_repositories_are_not_untracked_files() {
    let repo = TestRepo::new();
    repo.write("README.md", "outer\n");
    repo.commit("first");
    std::fs::create_dir_all(repo.file("inner")).unwrap();
    repo.git_in(&repo.file("inner"), &["init", "-q"]);
    repo.write("inner/file.txt", "inside\n");
    repo.write("other.txt", "outside\n");
    assert_eq!(read(&repo, false).untracked, ["other.txt"]);
}

#[test]
fn merge_conflicts_are_reported_with_the_head_version() {
    let repo = TestRepo::new();
    repo.write("shared.txt", "base\n");
    repo.commit("base");
    assert!(!status::has_conflicts(&Repo::open(repo.path()).unwrap()).unwrap());
    repo.git(&["switch", "-q", "-c", "topic"]);
    repo.write("shared.txt", "topic\n");
    repo.commit("topic");
    repo.git(&["switch", "-q", "main"]);
    repo.write("shared.txt", "main\n");
    repo.commit("main");
    let output = std::process::Command::new("git")
        .args(["merge", "topic"])
        .current_dir(repo.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", repo.path())
        .output()
        .unwrap();
    assert!(!output.status.success(), "the merge stops at the conflict");
    assert!(status::has_conflicts(&Repo::open(repo.path()).unwrap()).unwrap());

    let status = read(&repo, false);
    assert_eq!(
        summary(&status.changes),
        [(StatusKind::Conflicted, "shared.txt", None, false, true)]
    );
    assert_eq!(
        status.changes[0].head.map(|version| version.id),
        Some(blob(&repo, "HEAD:shared.txt"))
    );
    assert!(
        status.staged.is_empty() && status.unstaged.is_empty(),
        "a conflict is neither staged nor unstaged"
    );
}
