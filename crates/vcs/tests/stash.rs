mod support;

use support::TestRepo;
use vcs::Repo;
use vcs::changes::ChangeKind;

#[test]
fn reads_what_a_stash_took_and_names_it_as_git_does() {
    let repo = TestRepo::new();
    repo.write("tracked.txt", "one\n");
    repo.write("other.txt", "keep\n");
    repo.commit("start");
    repo.write("tracked.txt", "one\ntwo\n");
    repo.write("new.txt", "fresh\n");
    repo.git(&["stash", "push", "--include-untracked", "-m", "halfway"]);
    repo.write("other.txt", "keep\nmore\n");
    repo.git(&["stash", "push", "-m", "later"]);

    let gix = Repo::open(repo.path()).unwrap().gix();
    let stashes = vcs::refs::read(&gix).unwrap().stashes;
    assert_eq!(stashes.len(), 2);
    assert_eq!(stashes[0].message, "On main: later");
    let first = stashes[1].commit;

    let contents = vcs::stash::contents(&gix, first).unwrap();
    let tracked: Vec<(ChangeKind, &str)> = contents
        .tracked
        .iter()
        .map(|change| (change.kind, change.path.as_str()))
        .collect();
    assert_eq!(tracked, [(ChangeKind::Modified, "tracked.txt")]);
    let untracked: Vec<(ChangeKind, &str)> = contents
        .untracked
        .iter()
        .map(|change| (change.kind, change.path.as_str()))
        .collect();
    assert_eq!(untracked, [(ChangeKind::Added, "new.txt")]);
    assert_eq!(contents.base.to_string(), repo.git(&["rev-parse", "HEAD"]));

    assert_eq!(vcs::stash::reference(&gix, first).unwrap(), "stash@{1}");
    repo.git(&["stash", "drop", "stash@{0}"]);
    let gix = Repo::open(repo.path()).unwrap().gix();
    assert_eq!(vcs::stash::reference(&gix, first).unwrap(), "stash@{0}");
}
