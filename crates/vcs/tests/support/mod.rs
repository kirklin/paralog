#![allow(dead_code)]

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

/// A throwaway repository driven by the real `git` executable.
pub struct TestRepo {
    dir: TempDir,
    clock: Cell<i64>,
}

const START: i64 = 1_767_225_600; // 2026-01-01T00:00:00Z

impl TestRepo {
    pub fn new() -> Self {
        let repo = Self {
            dir: tempfile::tempdir().expect("a temporary directory can be created"),
            clock: Cell::new(START),
        };
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["config", "user.name", "Kirk"]);
        repo.git(&["config", "user.email", "kirk@example.com"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn file(&self, relative: &str) -> PathBuf {
        self.dir.path().join(relative)
    }

    /// Runs git in the repository, panicking with its output when it fails.
    pub fn git(&self, args: &[&str]) -> String {
        self.git_in(self.dir.path(), args)
    }

    pub fn git_in(&self, directory: &Path, args: &[&str]) -> String {
        let date = format!("{} +0800", self.clock.get());
        let output = Command::new("git")
            .args(args)
            .current_dir(directory)
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", self.dir.path())
            .output()
            .expect("git can be started");
        assert!(
            output.status.success(),
            "git {args:?} failed:\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("git prints UTF-8")
            .trim_end()
            .to_owned()
    }

    pub fn write(&self, relative: &str, content: &str) {
        let path = self.file(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("folders can be created");
        }
        std::fs::write(path, content).expect("the file can be written");
    }

    /// Advances the clock a minute and commits everything in the working tree.
    pub fn commit(&self, message: &str) -> String {
        self.clock.set(self.clock.get() + 60);
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// Runs git where it stops partway, as a merge with conflicts does.
    pub fn git_stopping(&self, args: &[&str]) {
        let date = format!("{} +0800", self.clock.get());
        let output = Command::new("git")
            .args(args)
            .current_dir(self.dir.path())
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", self.dir.path())
            .output()
            .expect("git can be started");
        assert!(!output.status.success(), "git {args:?} went through");
    }

    pub fn commit_file(&self, relative: &str, content: &str, message: &str) -> String {
        self.write(relative, content);
        self.commit(message)
    }

    pub fn tick(&self) {
        self.clock.set(self.clock.get() + 60);
    }
}
