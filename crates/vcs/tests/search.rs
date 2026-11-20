mod support;

use support::TestRepo;
use vcs::{ObjectId, Repo, search};

fn id(hex: &str) -> ObjectId {
    ObjectId::from_hex(hex.as_bytes()).expect("git prints valid ids")
}

#[test]
fn finds_commits_that_touch_a_file_or_folder() {
    let repo = TestRepo::new();
    let first = repo.commit_file("src/app/main.rs", "fn main() {}\n", "add main");
    let docs = repo.commit_file("docs/guide.md", "# Guide\n", "write the guide");
    let lib = repo.commit_file("src/lib.rs", "pub fn lib() {}\n", "add the library");
    let main_again = repo.commit_file(
        "src/app/main.rs",
        "fn main() { lib(); }\n",
        "call the library",
    );
    std::fs::remove_file(repo.file("docs/guide.md")).unwrap();
    let removed = repo.commit("remove the guide");
    let commits: Vec<ObjectId> = [&first, &docs, &lib, &main_again, &removed]
        .into_iter()
        .map(|hex| id(hex))
        .collect();
    let opened = Repo::open(repo.path()).unwrap();

    let touched = |paths: &[&str]| {
        let paths: Vec<String> = paths.iter().map(|path| path.to_string()).collect();
        search::commits_touching(&opened, &commits, &paths).unwrap()
    };
    assert_eq!(
        touched(&["src/app/main.rs"]),
        [true, false, false, true, false]
    );
    assert_eq!(touched(&["src"]), [true, false, true, true, false]);
    assert_eq!(touched(&["docs/"]), [false, true, false, false, true]);
    assert_eq!(
        touched(&["docs", "src/lib.rs"]),
        [false, true, true, false, true]
    );
    assert_eq!(touched(&["src/app/main.rs/inside"]), [false; 5]);
}

#[test]
fn lists_the_files_and_folders_of_a_commit() {
    let repo = TestRepo::new();
    repo.write("src/app/main.rs", "fn main() {}\n");
    repo.write("README.md", "hi\n");
    let head = repo.commit("files");
    let opened = Repo::open(repo.path()).unwrap();
    let paths = vcs::tree::paths(&opened.gix(), id(&head)).unwrap();
    let listed: Vec<(&str, bool)> = paths
        .iter()
        .map(|entry| (entry.path.as_str(), entry.folder))
        .collect();
    assert_eq!(
        listed,
        [
            ("README.md", false),
            ("src", true),
            ("src/app", true),
            ("src/app/main.rs", false)
        ]
    );
}

#[test]
fn matches_whole_messages() {
    let repo = TestRepo::new();
    let a = repo.commit_file("a.txt", "a\n", "fix: login\n\nThe token expired too early");
    let b = repo.commit_file("b.txt", "b\n", "feat: search");
    let opened = Repo::open(repo.path()).unwrap();
    let found = search::messages_matching(&opened, &[id(&a), id(&b)], &|message| {
        message.contains("token")
    })
    .unwrap();
    assert_eq!(found, [true, false]);
}
