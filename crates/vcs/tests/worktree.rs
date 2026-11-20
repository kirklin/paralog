mod support;

use support::TestRepo;
use vcs::refs::Head;
use vcs::worktree::{Worktree, worktrees};
use vcs::{ObjectId, Repo};

fn id(hex: &str) -> ObjectId {
    ObjectId::from_hex(hex.as_bytes()).expect("git prints valid ids")
}

#[test]
fn lists_the_main_working_tree_and_the_added_ones_from_any_of_them() {
    let repo = TestRepo::new();
    let first = repo.commit_file("notes.txt", "one\n", "docs: start the notes");
    let outside = tempfile::tempdir().unwrap();
    let base = outside.path().canonicalize().unwrap();
    let feature = base.join("feature");
    let detached = base.join("detached");
    let gone = base.join("gone");
    repo.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "feature",
        feature.to_str().unwrap(),
    ]);
    repo.git(&[
        "worktree",
        "add",
        "-q",
        "--detach",
        detached.to_str().unwrap(),
        &first,
    ]);
    repo.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "gone",
        gone.to_str().unwrap(),
    ]);
    repo.git(&[
        "worktree",
        "lock",
        "--reason",
        "on a stick",
        detached.to_str().unwrap(),
    ]);
    std::fs::remove_dir_all(&gone).unwrap();

    let main = repo.path().canonicalize().unwrap();
    let expected = vec![
        Worktree {
            path: main.clone(),
            head: Some(Head::Branch {
                name: "main".into(),
                target: id(&first),
            }),
            main: true,
            locked: None,
            prunable: false,
        },
        Worktree {
            path: detached.clone(),
            head: Some(Head::Detached { target: id(&first) }),
            main: false,
            locked: Some("on a stick".into()),
            prunable: false,
        },
        Worktree {
            path: feature.clone(),
            head: Some(Head::Branch {
                name: "feature".into(),
                target: id(&first),
            }),
            main: false,
            locked: None,
            prunable: false,
        },
        Worktree {
            path: gone,
            head: None,
            main: false,
            locked: None,
            prunable: true,
        },
    ];
    let from_main = worktrees(&Repo::open(&main).unwrap().gix()).unwrap();
    assert_eq!(from_main, expected);
    let from_feature = worktrees(&Repo::open(&feature).unwrap().gix()).unwrap();
    assert_eq!(from_feature, expected);
}
