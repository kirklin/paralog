//! Writes a repository with a long, branchy history for measuring how fast history loads.
//!
//! `cargo run --release -p vcs --example synthetic_repo -- <folder> <commits>`

use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

struct Feature {
    name: String,
    tip: u64,
    left: u32,
}

const WORDS: &[&str] = &[
    "parser", "login", "cache", "layout", "billing", "search", "upload", "graph", "sync",
    "settings", "theme", "export", "import", "queue", "worker", "router", "session", "token",
    "report", "chart", "editor", "preview", "commit", "branch", "merge", "history", "status",
];
const KINDS: &[&str] = &[
    "feat", "fix", "refactor", "perf", "chore", "test", "docs", "style",
];

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(
        args.next()
            .expect("usage: synthetic_repo <folder> <commits>"),
    );
    let total: u64 = args
        .next()
        .expect("usage: synthetic_repo <folder> <commits>")
        .parse()
        .expect("the commit count is a number");

    std::fs::create_dir_all(&folder).expect("the folder can be created");
    let status = Command::new("git")
        .args(["init", "-q", "-b", "main"])
        .current_dir(&folder)
        .status()
        .expect("git can be started");
    assert!(status.success());
    let mut import = Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(&folder)
        .stdin(Stdio::piped())
        .spawn()
        .expect("git fast-import can be started");
    let mut out = BufWriter::with_capacity(1 << 20, import.stdin.take().expect("stdin is piped"));

    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let authors: Vec<(String, String)> = (0..240)
        .map(|index| {
            (
                format!(
                    "{} {}",
                    WORDS[index % WORDS.len()],
                    KINDS[index % KINDS.len()]
                ),
                format!("dev{index}@example.com"),
            )
        })
        .collect();
    let mut time: u64 = 1_500_000_000;
    let mut mark: u64 = 0;
    let mut main_tip: Option<u64> = None;
    let mut features: Vec<Feature> = Vec::new();
    let mut feature_count = 0u64;
    let mut written = 0u64;

    let mut commit = |out: &mut BufWriter<_>,
                      random: &mut Random,
                      reference: &str,
                      parents: &[u64],
                      message: String|
     -> u64 {
        mark += 1;
        time += 1 + random.below(600);
        let (name, email) = &authors[random.below(authors.len() as u64) as usize];
        let file = random.below(400);
        writeln!(out, "commit {reference}").unwrap();
        writeln!(out, "mark :{mark}").unwrap();
        writeln!(out, "author {name} <{email}> {time} +0800").unwrap();
        writeln!(out, "committer {name} <{email}> {time} +0800").unwrap();
        writeln!(out, "data {}\n{message}", message.len()).unwrap();
        if let Some(first) = parents.first() {
            writeln!(out, "from :{first}").unwrap();
        }
        for parent in parents.iter().skip(1) {
            writeln!(out, "merge :{parent}").unwrap();
        }
        let content = format!("{mark}\n");
        writeln!(
            out,
            "M 100644 inline src/{}/file{file}.txt\ndata {}\n{content}",
            file % 20,
            content.len()
        )
        .unwrap();
        mark
    };

    let message = |random: &mut Random| {
        format!(
            "{}: {} the {} {}",
            KINDS[random.below(KINDS.len() as u64) as usize],
            ["add", "update", "remove", "rework", "speed up"][random.below(5) as usize],
            WORDS[random.below(WORDS.len() as u64) as usize],
            WORDS[random.below(WORDS.len() as u64) as usize]
        )
    };

    while written < total {
        let start_feature = features.len() < 8 && main_tip.is_some() && random.chance(12);
        if start_feature {
            feature_count += 1;
            features.push(Feature {
                name: format!(
                    "feature/{feature_count}-{}",
                    WORDS[(feature_count % WORDS.len() as u64) as usize]
                ),
                tip: main_tip.unwrap(),
                left: 1 + random.below(24) as u32,
            });
        }
        if !features.is_empty() && random.chance(55) {
            let index = random.below(features.len() as u64) as usize;
            let text = message(&mut random);
            let reference = format!("refs/heads/{}", features[index].name);
            let parent = features[index].tip;
            let new = commit(&mut out, &mut random, &reference, &[parent], text);
            written += 1;
            features[index].tip = new;
            features[index].left -= 1;
            if features[index].left == 0 {
                let feature = features.swap_remove(index);
                let text = format!("Merge branch '{}'", feature.name);
                let main = main_tip.expect("features start from main");
                main_tip = Some(commit(
                    &mut out,
                    &mut random,
                    "refs/heads/main",
                    &[main, feature.tip],
                    text,
                ));
                written += 1;
                writeln!(
                    out,
                    "reset refs/heads/{}\nfrom 0000000000000000000000000000000000000000\n",
                    feature.name
                )
                .unwrap();
            }
        } else {
            let text = message(&mut random);
            let parents: Vec<u64> = main_tip.into_iter().collect();
            main_tip = Some(commit(
                &mut out,
                &mut random,
                "refs/heads/main",
                &parents,
                text,
            ));
            written += 1;
            if written.is_multiple_of(5000) {
                writeln!(
                    out,
                    "reset refs/tags/v{}\nfrom :{}\n",
                    written / 5000,
                    main_tip.unwrap()
                )
                .unwrap();
            }
        }
    }
    drop(out);
    let status = import.wait().expect("git fast-import finishes");
    assert!(status.success(), "git fast-import failed");
    println!("wrote {written} commits to {}", folder.display());
}
