mod support;

use std::sync::atomic::AtomicBool;

use support::TestRepo;
use vcs::graph::{self, LayoutOptions, SortMode};
use vcs::history::CommitStore;
use vcs::refs::{self, Head};
use vcs::{ObjectId, Repo};

fn id(hex: &str) -> ObjectId {
    ObjectId::from_hex(hex.as_bytes()).expect("git prints valid ids")
}

/// main: a - b - c - merge(feature) - e ; feature: b - f1 - f2 ; tag v1 on b ; remote origin/main on c
fn sample() -> (TestRepo, Vec<String>) {
    let repo = TestRepo::new();
    let a = repo.commit_file("readme.md", "hello\n", "add readme");
    let b = repo.commit_file("src/lib.rs", "fn main() {}\n", "add library");
    repo.git(&["tag", "-a", "v1", "-m", "first release"]);
    repo.git(&["switch", "-q", "-c", "feature"]);
    let f1 = repo.commit_file("src/feature.rs", "one\n", "start feature");
    let f2 = repo.commit_file("src/feature.rs", "one\ntwo\n", "finish feature");
    repo.git(&["switch", "-q", "main"]);
    let c = repo.commit_file("readme.md", "hello\nworld\n", "extend readme");
    repo.git(&["update-ref", "refs/remotes/origin/main", &c]);
    repo.git(&["remote", "add", "origin", "https://example.com/sample.git"]);
    repo.git(&["update-ref", "refs/remotes/origin/main", &c]);
    repo.tick();
    repo.git(&["merge", "-q", "--no-ff", "feature", "-m", "merge feature"]);
    let merge = repo.git(&["rev-parse", "HEAD"]);
    let e = repo.commit_file("notes.txt", "done\n", "write notes");
    (repo, vec![a, b, c, f1, f2, merge, e])
}

#[test]
fn reads_branches_tags_remotes_and_head() {
    let (repo, commits) = sample();
    repo.git(&["branch", "--set-upstream-to=origin/main", "main"]);
    let opened = Repo::open(repo.path()).unwrap();
    let refs = refs::read(&opened.gix()).unwrap();

    assert_eq!(
        refs.head,
        Head::Branch {
            name: "main".into(),
            target: id(&commits[6])
        }
    );
    let names: Vec<_> = refs
        .branches
        .iter()
        .map(|branch| branch.name.as_str())
        .collect();
    assert_eq!(names, ["feature", "main"]);
    assert_eq!(
        refs.branch("main").unwrap().upstream.as_deref(),
        Some("origin/main")
    );
    assert_eq!(refs.branch("feature").unwrap().upstream, None);
    assert_eq!(refs.remote_branches.len(), 1);
    assert_eq!(refs.remote_branches[0].short(), "origin/main");
    assert_eq!(refs.remote_branches[0].target, id(&commits[2]));
    assert_eq!(refs.tags.len(), 1);
    assert_eq!(refs.tags[0].name, "v1");
    assert_eq!(refs.tags[0].target, id(&commits[1]));
    assert!(refs.tags[0].annotated);
    assert_eq!(refs.remotes[0].name, "origin");
    assert_eq!(
        refs.remotes[0].fetch_url.as_deref(),
        Some("https://example.com/sample.git")
    );
    assert_eq!(refs.operation, None);
    assert!(refs.stashes.is_empty());
}

#[test]
fn recent_branches_come_from_the_log_of_head() {
    let (repo, _) = sample();
    repo.git(&["switch", "-q", "-c", "topic"]);
    repo.git(&["switch", "-q", "feature"]);
    repo.git(&["switch", "-q", "--detach", "HEAD~1"]);
    repo.git(&["switch", "-q", "main"]);
    repo.git(&["branch", "-D", "topic"]);
    let opened = Repo::open(repo.path()).unwrap();
    assert_eq!(
        refs::recent_branches(&opened.gix(), 5).unwrap(),
        ["main", "feature"]
    );
    assert_eq!(refs::recent_branches(&opened.gix(), 1).unwrap(), ["main"]);
}

#[test]
fn branch_names_follow_the_rules_of_git() {
    for name in ["feat/login", "fix-42", "release/2026.11", "用户/登录"] {
        assert!(refs::is_valid_branch_name(name), "{name} is valid");
    }
    for name in [
        "", "HEAD", "-x", "a..b", "a b", "a~1", "a^", "a:b", "end/", "a.lock", "a//b", "@{x",
    ] {
        assert!(!refs::is_valid_branch_name(name), "{name:?} is not valid");
    }
}

#[test]
fn reads_stashes_newest_first() {
    let (repo, _) = sample();
    repo.write("readme.md", "changed\n");
    repo.git(&["stash", "push", "-q", "-m", "first change"]);
    repo.write("notes.txt", "changed again\n");
    repo.git(&["stash", "push", "-q", "-m", "second change"]);
    let refs = refs::read(&Repo::open(repo.path()).unwrap().gix()).unwrap();
    let messages: Vec<_> = refs
        .stashes
        .iter()
        .map(|stash| stash.message.as_str())
        .collect();
    assert_eq!(
        messages,
        ["On main: second change", "On main: first change"]
    );
}

#[test]
fn loads_every_reachable_commit_with_its_details() {
    let (repo, commits) = sample();
    let opened = Repo::open(repo.path()).unwrap();
    let gix = opened.gix();
    let refs = refs::read(&gix).unwrap();
    let mut store = CommitStore::default();
    let read = store
        .load(&opened, &refs.tips(), &AtomicBool::new(false), |_| {})
        .unwrap();
    assert_eq!(read, Some(7));
    let merge = store.index_of(&id(&commits[5])).unwrap();
    let row = store.row(merge);
    assert_eq!(row.subject, "merge feature");
    assert_eq!(row.author.name, "Kirk");
    assert_eq!(row.author.email, "kirk@example.com");
    assert_eq!(row.parents.len(), 2);
    assert_eq!(store.id(row.parents[0]), id(&commits[2]));
    assert_eq!(store.id(row.parents[1]), id(&commits[4]));

    // Loading again only reads what is new.
    let f = repo.commit_file("later.txt", "x\n", "later");
    let refs = refs::read(&opened.gix()).unwrap();
    let read = store
        .load(&opened, &refs.tips(), &AtomicBool::new(false), |_| {})
        .unwrap();
    assert_eq!(read, Some(1));
    assert_eq!(store.row(store.index_of(&id(&f)).unwrap()).subject, "later");
}

#[test]
fn reads_the_shape_from_the_commit_graph_file_and_newer_commits_from_objects() {
    let (repo, commits) = sample();
    repo.git(&["commit-graph", "write", "--reachable"]);
    assert!(repo.file(".git/objects/info/commit-graph").exists());
    let newer = repo.commit_file("after-graph.txt", "x\n", "after the graph was written");
    let opened = Repo::open(repo.path()).unwrap();
    let refs = refs::read(&opened.gix()).unwrap();
    let mut store = CommitStore::default();
    let read = store
        .load(&opened, &refs.tips(), &AtomicBool::new(false), |_| {})
        .unwrap();
    assert_eq!(read, Some(8));
    let newer = store.row(store.index_of(&id(&newer)).unwrap());
    assert_eq!(newer.subject, "after the graph was written");
    assert_eq!(store.id(newer.parents[0]), id(&commits[6]));
    let merge = store.row(store.index_of(&id(&commits[5])).unwrap());
    assert_eq!(merge.subject, "merge feature");
    assert_eq!(merge.author.email, "kirk@example.com");
    assert_eq!(merge.parents.len(), 2);
    assert_eq!(store.id(merge.parents[1]), id(&commits[4]));
    assert!(merge.commit_time > 0 && merge.author_time == merge.commit_time);
    let (dag, _) = store.dag(&refs.tips());
    assert_eq!(dag.len(), 8);
}

#[test]
fn builds_a_sorted_graph_of_the_history() {
    let (repo, commits) = sample();
    let opened = Repo::open(repo.path()).unwrap();
    let gix = opened.gix();
    let refs = refs::read(&gix).unwrap();
    let mut store = CommitStore::default();
    store
        .load(&opened, &refs.tips(), &AtomicBool::new(false), |_| {})
        .unwrap();
    let (dag, nodes) = store.dag(&refs.tips());
    assert_eq!(dag.len(), 7);
    let order = graph::sort(&dag, SortMode::Standard);
    let subjects: Vec<_> = order
        .iter()
        .map(|node| store.row(nodes[*node as usize]).subject)
        .collect();
    assert_eq!(
        subjects,
        [
            "write notes",
            "merge feature",
            "finish feature",
            "start feature",
            "extend readme",
            "add library",
            "add readme"
        ]
    );
    let head = store.index_of(&id(&commits[6])).unwrap();
    let head_node = nodes.iter().position(|index| *index == head).unwrap() as u32;
    let mainline = dag.first_parent_chains(&[head_node]);
    let layout = graph::layout(&dag, order, &mainline, LayoutOptions::default(), 8);
    // The merged feature runs in the second column next to main.
    assert_eq!(layout.row(2).lane, 1);
    assert_eq!(layout.row(3).lane, 1);
    assert_eq!(layout.row(4).lane, 0);
    assert_eq!(layout.width(0..layout.len()), 2);
}

#[test]
fn finds_nested_repositories() {
    let outer = TestRepo::new();
    outer.commit_file("a.txt", "a\n", "outer");
    let nested = outer.file("services/api");
    std::fs::create_dir_all(&nested).unwrap();
    outer.git_in(&nested, &["init", "-q", "-b", "main"]);
    std::fs::create_dir_all(outer.file("node_modules/pkg/.git")).unwrap();
    let found = vcs::find_repositories(outer.path(), 4);
    let canonical = |path: &std::path::Path| path.canonicalize().unwrap();
    assert_eq!(found, vec![canonical(outer.path()), canonical(&nested)]);
}
