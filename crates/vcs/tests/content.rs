mod support;

use support::TestRepo;
use vcs::Repo;

#[test]
fn writes_files_for_the_working_tree_with_the_repository_s_line_endings() {
    let repo = TestRepo::new();
    repo.commit_file("notes.txt", "one\n", "docs: start the notes");
    let opened = Repo::open(repo.path()).unwrap();
    assert_eq!(
        vcs::content::worktree_form(&opened.gix(), "notes.txt", b"one\ntwo\n").unwrap(),
        b"one\ntwo\n"
    );

    repo.git(&["config", "core.autocrlf", "true"]);
    let opened = Repo::open(repo.path()).unwrap();
    assert_eq!(
        vcs::content::worktree_form(&opened.gix(), "notes.txt", b"one\ntwo\n").unwrap(),
        b"one\r\ntwo\r\n"
    );
}
