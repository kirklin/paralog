mod support;

use support::TestRepo;
use vcs::changes::{self, ChangeKind, FileMode};
use vcs::history;
use vcs::{ObjectId, Repo};

fn id(hex: &str) -> ObjectId {
    ObjectId::from_hex(hex.as_bytes()).expect("git prints valid ids")
}

#[test]
fn lists_added_modified_deleted_and_renamed_files() {
    let repo = TestRepo::new();
    repo.write("keep.txt", "one\n");
    repo.write(
        "old-name.rs",
        "fn renamed() {\n    let value = 1;\n    let other = 2;\n}\n",
    );
    repo.write("gone.txt", "bye\n");
    let first = repo.commit("first");
    repo.write("keep.txt", "one\ntwo\n");
    std::fs::create_dir_all(repo.file("src")).unwrap();
    repo.git(&["mv", "old-name.rs", "src/new-name.rs"]);
    std::fs::remove_file(repo.file("gone.txt")).unwrap();
    repo.write("added/new.txt", "hello\n");
    let second = repo.commit("second");

    let opened = Repo::open(repo.path()).unwrap();
    let gix = opened.gix();
    let files = changes::of_commit(&gix, id(&second), 0).unwrap();
    let summary: Vec<_> = files
        .iter()
        .map(|file| (file.kind, file.path.as_str(), file.old_path.as_deref()))
        .collect();
    assert_eq!(
        summary,
        [
            (ChangeKind::Added, "added/new.txt", None),
            (ChangeKind::Deleted, "gone.txt", None),
            (ChangeKind::Modified, "keep.txt", None),
            (ChangeKind::Renamed, "src/new-name.rs", Some("old-name.rs")),
        ]
    );
    assert_eq!(files[0].new.unwrap().mode, FileMode::Regular);
    assert!(files[1].new.is_none());

    // The first commit adds everything.
    let root = changes::of_commit(&gix, id(&first), 0).unwrap();
    assert!(root.iter().all(|file| file.kind == ChangeKind::Added));
    assert_eq!(root.len(), 3);
}

#[test]
fn reads_the_full_message_and_both_signatures() {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.git(&["add", "-A"]);
    repo.git(&[
        "-c",
        "user.name=Committer",
        "commit",
        "-q",
        "--author=Author Name <author@example.com>",
        "-m",
        "subject line\n\nbody paragraph one\nstill one\n\nparagraph two",
    ]);
    let head = repo.git(&["rev-parse", "HEAD"]);
    let details = history::details(&Repo::open(repo.path()).unwrap().gix(), id(&head)).unwrap();
    assert_eq!(details.subject(), "subject line");
    assert_eq!(
        details.body(),
        "body paragraph one\nstill one\n\nparagraph two"
    );
    assert_eq!(details.author.name, "Author Name");
    assert_eq!(details.author.email, "author@example.com");
    assert_eq!(details.committer.name, "Committer");
    assert_eq!(details.author.offset, 8 * 3600);
    assert!(details.parents.is_empty());
    assert!(!details.signed);
}
