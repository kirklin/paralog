//! Measures each step between opening a repository and having its history laid out.
//!
//! `cargo run --release -p vcs --example load_history -- <repository>`

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use vcs::graph::{self, LayoutOptions, SortMode};
use vcs::history::CommitStore;
use vcs::{Repo, refs};

fn main() {
    let path = PathBuf::from(
        std::env::args()
            .nth(1)
            .expect("usage: load_history <repository>"),
    );
    let started = Instant::now();
    let repo = Repo::discover(&path).expect("the repository opens");
    let gix = repo.gix();
    let refs = refs::read(&gix).expect("the refs can be read");
    println!("refs: {} in {:?}", refs.tips().len(), started.elapsed());

    let step = Instant::now();
    let mut store = CommitStore::default();
    let read = store
        .load(&repo, &refs.tips(), &AtomicBool::new(false), |_| {})
        .expect("the history loads")
        .expect("nothing cancels the load");
    println!("load: {read} commits in {:?}", step.elapsed());

    let step = Instant::now();
    let (dag, nodes) = store.dag(&refs.tips());
    println!("graph: {} nodes in {:?}", dag.len(), step.elapsed());

    for mode in [SortMode::Standard, SortMode::Date] {
        let step = Instant::now();
        let order = graph::sort(&dag, mode);
        println!("sort {mode:?}: {:?}", step.elapsed());
        let step = Instant::now();
        let head = refs
            .head
            .target()
            .and_then(|target| store.index_of(&target))
            .and_then(|index| nodes.iter().position(|node| *node == index))
            .map(|node| node as u32);
        let mainline = dag.first_parent_chains(&head.into_iter().collect::<Vec<_>>());
        let layout = graph::layout(&dag, order, &mainline, LayoutOptions::default(), 8);
        println!(
            "layout {mode:?}: {:?}, widest row {} columns",
            step.elapsed(),
            layout.width(0..layout.len())
        );
    }
    println!("total: {:?}", started.elapsed());
}
