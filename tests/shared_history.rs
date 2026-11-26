mod support;

use gpui::TestAppContext;
use support::{Fixture, open_workspace, wait};

#[gpui::test]
fn working_trees_of_one_repository_share_its_history(cx: &mut TestAppContext) {
    let fixture = Fixture::two_repositories();
    fixture.git(&[
        "-C",
        "api",
        "worktree",
        "add",
        "-q",
        "-b",
        "side",
        "../api-side",
    ]);
    fixture.write("api-side/notes.md", "- on the side\n");
    fixture.git(&["-C", "api-side", "add", "-A"]);
    fixture.git(&[
        "-C",
        "api-side",
        "commit",
        "-q",
        "-m",
        "docs: note the side",
    ]);
    let (workspace, cx) = open_workspace(&fixture, cx);
    let repos = workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).repos().len()
    });
    assert_eq!(repos, 3, "the working tree is a folder of its own");
    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| !workspace.log().read(cx).is_filtering())
    });
    // `api` shows once, with what its other working tree committed.
    let mut shown: Vec<String> = workspace.read_with(cx, |workspace, cx| {
        let snapshot = workspace.log().read(cx).snapshot().unwrap().clone();
        (0..snapshot.len())
            .map(|row| snapshot.commit(row).1.subject.to_owned())
            .collect()
    });
    shown.sort();
    assert_eq!(
        shown,
        ["chore: start", "chore: start", "docs: note the side"]
    );
    let side = fixture.git(&["-C", "api-side", "rev-parse", "HEAD"]);
    workspace.read_with(cx, |workspace, cx| {
        let log = workspace.log().read(cx);
        let data = log.data().unwrap();
        let names: Vec<&str> = data
            .histories()
            .map(|(_, history)| history.name.as_ref())
            .collect();
        assert_eq!(names, ["api", "web"]);
        // A commit asked for through the working tree is found in the shared history.
        let linked = data
            .repos
            .iter()
            .position(|history| history.name.as_ref() == "api-side")
            .unwrap();
        let node = data.node_of(linked, &side.parse().unwrap()).unwrap();
        let (repo, commit) = data.commit(node);
        assert_eq!(data.repos[repo].name.as_ref(), "api");
        assert_eq!(commit.subject, "docs: note the side");
        assert_eq!(data.heads[linked], Some(node));
    });
}
