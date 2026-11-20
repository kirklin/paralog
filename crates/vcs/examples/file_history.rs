//! Measures finding the commits that changed one file and blaming the file.
//!
//! `cargo run --release -p vcs --example file_history -- <repository> <path>`

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use vcs::history::CommitStore;
use vcs::{Repo, refs};

fn main() {
    let mut arguments = std::env::args().skip(1);
    let repository = PathBuf::from(
        arguments
            .next()
            .expect("usage: file_history <repository> <path>"),
    );
    let path = arguments
        .next()
        .expect("usage: file_history <repository> <path>");
    let repo = Repo::discover(&repository).expect("the repository opens");
    let refs = refs::read(&repo.gix()).expect("the refs can be read");
    let head = refs.head.target().expect("HEAD points at a commit");

    let step = Instant::now();
    let mut store = CommitStore::default();
    store
        .load(&repo, &refs.tips(), &AtomicBool::new(false), |_| {})
        .expect("the history loads")
        .expect("nothing cancels the load");
    println!("load: {} commits in {:?}", store.len(), step.elapsed());

    let step = Instant::now();
    let revisions =
        vcs::file_history::file_history(&repo, &store, head, &path, &AtomicBool::new(false))
            .expect("the history of the file can be read")
            .expect("nothing cancels it");
    println!(
        "history: {} commits in {:?}",
        revisions.len(),
        step.elapsed()
    );

    let step = Instant::now();
    let blame = vcs::blame::of_commit(&repo.gix(), head, &path).expect("the file can be blamed");
    println!("blame: {} lines in {:?}", blame.lines.len(), step.elapsed());
}
