mod support;

use support::TestRepo;
use vcs::Repo;
use vcs::merge::{self, ChangeKind, Pick};

/// A merge of `topic` into `main` stopped where both changed the second line of
/// `shared.txt`, while `topic` alone changed its last line.
fn stopped_merge() -> TestRepo {
    let repo = TestRepo::new();
    repo.write("shared.txt", "first\nsecond\nthird\nfourth\nfifth\n");
    repo.commit("base");
    repo.git(&["switch", "-q", "-c", "topic"]);
    repo.write(
        "shared.txt",
        "first\nsecond on topic\nthird\nfourth\nfifth on topic\n",
    );
    repo.commit("topic");
    repo.git(&["switch", "-q", "main"]);
    repo.write(
        "shared.txt",
        "first\nsecond on main\nthird\nfourth\nfifth\n",
    );
    repo.commit("main");
    let output = std::process::Command::new("git")
        .args(["merge", "topic"])
        .current_dir(repo.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", repo.path())
        .output()
        .unwrap();
    assert!(!output.status.success(), "the merge stops at the conflict");
    repo
}

fn text(repo: &gix::Repository, id: Option<vcs::ObjectId>) -> String {
    String::from_utf8(vcs::content::blob(repo, id.expect("the side has the file")).unwrap())
        .unwrap()
}

#[test]
fn reads_the_three_versions_of_a_conflicted_file() {
    let repo = stopped_merge();
    let gix = Repo::open(repo.path()).unwrap().gix();
    let stages = merge::stages(&gix, "shared.txt").unwrap();
    let base = text(&gix, stages.base);
    let ours = text(&gix, stages.ours);
    let theirs = text(&gix, stages.theirs);
    assert_eq!(base, "first\nsecond\nthird\nfourth\nfifth\n");
    assert_eq!(ours, "first\nsecond on main\nthird\nfourth\nfifth\n");
    assert_eq!(
        theirs,
        "first\nsecond on topic\nthird\nfourth\nfifth on topic\n"
    );

    let changes = merge::changes(&base, &ours, &theirs);
    let kinds: Vec<ChangeKind> = changes.iter().map(|change| change.kind).collect();
    assert_eq!(kinds, [ChangeKind::Conflict, ChangeKind::Theirs]);
    let picks: Vec<Pick> = changes.iter().map(|change| change.automatic()).collect();
    assert_eq!(
        merge::merged(&base, &ours, &theirs, &changes, &picks),
        "first\nsecond\nthird\nfourth\nfifth on topic\n"
    );

    let clean = merge::stages(&gix, "missing.txt").unwrap();
    assert_eq!(clean, merge::Stages::default());

    let topic = repo.git(&["rev-parse", "topic"]);
    assert_eq!(
        merge::incoming_commit(&gix)
            .unwrap()
            .map(|id| id.to_string()),
        Some(topic)
    );
}
