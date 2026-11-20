mod support;

use std::path::{Path, PathBuf};

use support::TestRepo;
use vcs::command::{Console, GitCommand};

/// The value of `name` in `listing`, lines of `NAME=value`.
fn value_of<'a>(listing: &'a str, name: &str) -> Option<&'a str> {
    listing
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
}

#[test]
fn git_runs_in_the_environment_of_the_login_shell() {
    let repo = TestRepo::new();
    let shell = Path::new("/bin/sh");
    let login = vcs::shell::login_environment(shell).unwrap();
    let path = login
        .iter()
        .find(|(name, _)| name == "PATH")
        .map(|(_, value)| value.to_string_lossy().into_owned())
        .expect("the login shell has a search path");

    vcs::command::use_login_environment(PathBuf::from(shell));
    let command =
        GitCommand::new(repo.path()).args(["-c", "alias.environment=!env", "environment"]);
    let output = vcs::command::run(&command, "notes", &Console::default()).unwrap();
    assert!(output.success(), "{}", output.stderr);
    let seen = value_of(&output.stdout, "PATH").expect("git passes a search path on");
    assert!(
        seen.ends_with(&format!(":{path}")),
        "hooks and aliases see the login shell's search path after git's own folder: {seen}"
    );
    assert_eq!(
        value_of(&output.stdout, "GIT_TERMINAL_PROMPT"),
        Some("0"),
        "the app's own settings still apply"
    );
    assert!(vcs::command::version(Path::new("git")).is_ok());
}
