use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use parking_lot::Mutex;

/// A `git` invocation in a repository.
#[derive(Clone, Debug)]
pub struct GitCommand {
    pub root: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
    pub stdin: Option<Vec<u8>>,
}

impl GitCommand {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            args: Vec::new(),
            env: Vec::new(),
            stdin: None,
        }
    }

    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().to_owned());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.args
            .extend(args.into_iter().map(|arg| arg.as_ref().to_owned()));
        self
    }

    pub fn env(mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.env
            .push((key.as_ref().to_owned(), value.as_ref().to_owned()));
        self
    }

    pub fn stdin(mut self, input: impl Into<Vec<u8>>) -> Self {
        self.stdin = Some(input.into());
        self
    }

    /// The command as it would be typed, quoting what needs quotes.
    pub fn display(&self) -> String {
        let mut text = String::from("git");
        for arg in &self.args {
            let arg = arg.to_string_lossy();
            text.push(' ');
            if arg.is_empty()
                || arg
                    .chars()
                    .any(|character| character.is_whitespace() || "'\"$`\\".contains(character))
            {
                text.push('\'');
                text.push_str(&arg.replace('\'', "'\\''"));
                text.push('\'');
            } else {
                text.push_str(&arg);
            }
        }
        text
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

/// One line the console shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConsoleLine {
    Command { repo: String, text: String },
    Output { stream: Stream, text: String },
    Finished { code: i32, duration: Duration },
}

type Listener = Box<dyn Fn() + Send + Sync>;

/// Every git command run for a project and what it printed, newest last.
#[derive(Clone, Default)]
pub struct Console {
    lines: Arc<Mutex<Vec<(i64, ConsoleLine)>>>,
    listeners: Arc<Mutex<Vec<Listener>>>,
}

impl Console {
    pub fn push(&self, line: ConsoleLine) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs() as i64)
            .unwrap_or_default();
        self.lines.lock().push((now, line));
        for listener in self.listeners.lock().iter() {
            listener();
        }
    }

    /// Calls `listener` whenever a line arrives, from whichever thread runs the command.
    pub fn subscribe(&self, listener: impl Fn() + Send + Sync + 'static) {
        self.listeners.lock().push(Box::new(listener));
    }

    pub fn len(&self) -> usize {
        self.lines.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.lock().is_empty()
    }

    /// Lines `range` with the time each arrived.
    pub fn lines(&self, range: std::ops::Range<usize>) -> Vec<(i64, ConsoleLine)> {
        let lines = self.lines.lock();
        lines[range.start.min(lines.len())..range.end.min(lines.len())].to_vec()
    }

    pub fn clear(&self) {
        self.lines.lock().clear();
        for listener in self.listeners.lock().iter() {
            listener();
        }
    }
}

/// What a finished command returned.
#[derive(Clone, Debug)]
pub struct Output {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    pub fn success(&self) -> bool {
        self.code == 0
    }

    /// Fails with what git printed when the command did not succeed.
    pub fn check(self, command: &GitCommand) -> Result<Output> {
        if self.success() {
            return Ok(self);
        }
        let mut message = self.stderr.trim().to_owned();
        if message.is_empty() {
            message = self.stdout.trim().to_owned();
        }
        Err(GitError {
            command: command.display(),
            code: self.code,
            message,
        }
        .into())
    }
}

/// A git command that did not succeed. It reads as what git printed about it.
#[derive(Clone, Debug)]
pub struct GitError {
    pub command: String,
    pub code: i32,
    pub message: String,
}

impl std::fmt::Display for GitError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.message.is_empty() {
            write!(formatter, "{} exited with code {}", self.command, self.code)
        } else {
            formatter.write_str(&self.message)
        }
    }
}

impl std::error::Error for GitError {}

/// Environment every command runs with: no pager, no terminal prompts, plain output, and
/// paths taken literally.
fn base_environment(command: &mut Command) {
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_PAGER", "cat")
        .env("PAGER", "cat")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C.UTF-8")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE");
}

/// Extra environment for every command, such as the program that answers password prompts.
static EXTRA_ENVIRONMENT: Mutex<Vec<(OsString, OsString)>> = Mutex::new(Vec::new());

/// The Git program the user chose; `git` found on the search path when unset.
static PROGRAM: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Runs `program` for every later command, or `git` from the search path when `None`.
pub fn set_program(program: Option<PathBuf>) {
    *PROGRAM.lock() = program;
}

/// The Git program commands run.
pub fn program() -> PathBuf {
    PROGRAM
        .lock()
        .clone()
        .unwrap_or_else(|| PathBuf::from("git"))
}

/// The version `program` reports, such as `2.47.1`, or why it could not be run.
pub fn version(program: &Path) -> Result<String> {
    let output = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("{} can be started", program.display()))?;
    let text = String::from_utf8_lossy(&output.stdout);
    anyhow::ensure!(
        output.status.success(),
        "{} --version failed: {}",
        program.display(),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let version = text.trim().strip_prefix("git version ").with_context(|| {
        format!(
            "{} is not Git: it says {:?}",
            program.display(),
            text.trim()
        )
    })?;
    Ok(version.to_owned())
}

/// Sets environment variables every later command gets, replacing earlier values of the same
/// variables and keeping the others.
pub fn set_environment(variables: Vec<(OsString, OsString)>) {
    let mut environment = EXTRA_ENVIRONMENT.lock();
    for (key, value) in variables {
        environment.retain(|(existing, _)| *existing != key);
        environment.push((key, value));
    }
}

/// Runs `command`, writing it and its output to `console` as it goes.
pub fn run(command: &GitCommand, repo_name: &str, console: &Console) -> Result<Output> {
    let started = Instant::now();
    console.push(ConsoleLine::Command {
        repo: repo_name.to_owned(),
        text: command.display(),
    });
    let mut process = Command::new(program());
    process
        .args(["-c", "core.quotepath=false", "-c", "color.ui=false"])
        .args(&command.args)
        .current_dir(&command.root)
        .stdin(if command.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    base_environment(&mut process);
    for (key, value) in EXTRA_ENVIRONMENT.lock().iter() {
        process.env(key, value);
    }
    for (key, value) in &command.env {
        process.env(key, value);
    }
    let mut child = process
        .spawn()
        .with_context(|| format!("{} can be started", command.display()))?;
    if let Some(input) = &command.stdin {
        let mut stdin = child.stdin.take().expect("stdin is piped");
        stdin.write_all(input).context("git reads its input")?;
    }
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    let error_console = console.clone();
    let errors = std::thread::spawn(move || read_lines(stderr, Stream::Stderr, &error_console));
    let out = read_lines(stdout, Stream::Stdout, console);
    let err = errors.join().expect("the stderr reader finishes");
    let status = child.wait().context("git finishes")?;
    let code = status.code().unwrap_or(-1);
    console.push(ConsoleLine::Finished {
        code,
        duration: started.elapsed(),
    });
    Ok(Output {
        code,
        stdout: out,
        stderr: err,
    })
}

/// Collects a stream while echoing it to the console line by line; progress lines that end
/// in a carriage return replace each other.
fn read_lines(stream: impl Read, kind: Stream, console: &Console) -> String {
    let mut reader = BufReader::new(stream);
    let mut all = Vec::new();
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        let read = reader.read_until(b'\n', &mut buffer).unwrap_or(0);
        if read == 0 {
            break;
        }
        all.extend_from_slice(&buffer);
        let text = String::from_utf8_lossy(&buffer);
        let last = text
            .trim_end_matches(['\n', '\r'])
            .rsplit('\r')
            .next()
            .unwrap_or("")
            .to_owned();
        if !last.is_empty() {
            console.push(ConsoleLine::Output {
                stream: kind,
                text: last,
            });
        }
    }
    String::from_utf8_lossy(&all).into_owned()
}

/// Runs `command` and fails when it does.
pub fn run_checked(command: &GitCommand, repo_name: &str, console: &Console) -> Result<Output> {
    run(command, repo_name, console)?.check(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_commands_the_way_they_are_typed() {
        let command = GitCommand::new(Path::new("/tmp")).args([
            "commit",
            "-m",
            "fix: it's done",
            "--",
            "a b.txt",
        ]);
        assert_eq!(
            command.display(),
            "git commit -m 'fix: it'\\''s done' -- 'a b.txt'"
        );
    }

    #[test]
    fn records_commands_and_their_output() {
        let directory = tempfile::tempdir().unwrap();
        let console = Console::default();
        let output = run(
            &GitCommand::new(directory.path()).args(["init", "-q", "-b", "main"]),
            "demo",
            &console,
        )
        .unwrap();
        assert!(output.success());
        let failed = run(
            &GitCommand::new(directory.path()).args(["rev-parse", "HEAD"]),
            "demo",
            &console,
        )
        .unwrap();
        assert!(!failed.success());
        let error = failed
            .clone()
            .check(&GitCommand::new(directory.path()).args(["rev-parse", "HEAD"]))
            .unwrap_err();
        let error = error.downcast_ref::<GitError>().unwrap();
        assert_eq!(error.code, 128);
        assert_eq!(error.command, "git rev-parse HEAD");
        assert!(error.to_string().contains("HEAD"));
        let lines = console.lines(0..console.len());
        assert!(
            matches!(&lines[0].1, ConsoleLine::Command { text, .. } if text == "git init -q -b main")
        );
        assert!(matches!(lines[1].1, ConsoleLine::Finished { code: 0, .. }));
        assert!(lines.iter().any(|(_, line)| matches!(
            line,
            ConsoleLine::Output {
                stream: Stream::Stderr,
                ..
            }
        )));
    }

    #[test]
    fn tells_the_version_of_a_git_program_and_rejects_others() {
        let version = version(Path::new("git")).unwrap();
        assert!(
            version.starts_with(|first: char| first.is_ascii_digit()),
            "{version}"
        );
        let missing = version_error(Path::new("/nowhere/git"));
        assert!(missing.contains("/nowhere/git can be started"), "{missing}");
        let other = version_error(Path::new("/bin/echo"));
        assert!(other.contains("is not Git"), "{other}");
    }

    fn version_error(program: &Path) -> String {
        format!("{:#}", version(program).unwrap_err())
    }
}
