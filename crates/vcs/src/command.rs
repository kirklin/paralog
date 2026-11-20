use std::ffi::{OsStr, OsString};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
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

/// Whether commands run in the environment of the user's login shell, which
/// [`LOGIN_ENVIRONMENT`] holds once it is read.
static LOGIN_EXPECTED: AtomicBool = AtomicBool::new(false);

/// The environment of the user's login shell, or why it could not be read.
static LOGIN_ENVIRONMENT: OnceLock<Result<Vec<(OsString, OsString)>, String>> = OnceLock::new();

/// Reads the environment login shell `shell` sets up, in the background, for every later
/// command to run in, as from a terminal; commands that start before it is read wait for it.
pub fn use_login_environment(shell: PathBuf) {
    LOGIN_EXPECTED.store(true, Ordering::SeqCst);
    std::thread::spawn(move || {
        let environment =
            crate::shell::login_environment(&shell).map_err(|error| format!("{error:#}"));
        LOGIN_ENVIRONMENT
            .set(environment)
            .expect("the login environment is read once");
    });
}

/// Gives `process` the environment of the login shell when commands run in it, waiting
/// while it is read.
fn login_environment(process: &mut Command) -> Result<()> {
    if !LOGIN_EXPECTED.load(Ordering::SeqCst) {
        return Ok(());
    }
    match LOGIN_ENVIRONMENT.wait() {
        Ok(variables) => {
            process.envs(variables.iter().map(|(name, value)| (name, value)));
            Ok(())
        }
        Err(error) => anyhow::bail!("the environment of the login shell can't be read: {error}"),
    }
}

/// Gives `process`, a program Git works with such as GnuPG, the environment Git commands run
/// in.
pub fn tool_environment(process: &mut Command) -> Result<()> {
    login_environment(process)?;
    for (key, value) in EXTRA_ENVIRONMENT.lock().iter() {
        process.env(key, value);
    }
    Ok(())
}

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

/// The Git programs chosen for single projects, by the folder of the project.
static PROJECT_PROGRAMS: Mutex<Vec<(PathBuf, PathBuf)>> = Mutex::new(Vec::new());

/// Runs `program` for the commands in `folder` and the folders inside it, in place of the
/// program of every project; `None` goes back to that one.
pub fn set_project_program(folder: &Path, program: Option<PathBuf>) {
    let mut programs = PROJECT_PROGRAMS.lock();
    programs.retain(|(known, _)| known != folder);
    if let Some(program) = program {
        programs.push((folder.to_path_buf(), program));
    }
}

/// The Git program commands in `folder` run: the one chosen for the project holding it, or
/// the one of every project.
pub fn program_for(folder: &Path) -> PathBuf {
    PROJECT_PROGRAMS
        .lock()
        .iter()
        .filter(|(project, _)| folder.starts_with(project))
        .max_by_key(|(project, _)| project.as_os_str().len())
        .map(|(_, program)| program.clone())
        .unwrap_or_else(program)
}

/// Where `git` from the search path is, as commands find it, or `None` when it isn't there.
pub fn find_on_path() -> Option<PathBuf> {
    let search = match LOGIN_EXPECTED.load(Ordering::SeqCst) {
        true => LOGIN_ENVIRONMENT
            .wait()
            .as_ref()
            .ok()
            .and_then(|variables| {
                variables
                    .iter()
                    .find(|(name, _)| name == "PATH")
                    .map(|(_, value)| value.clone())
            }),
        false => std::env::var_os("PATH"),
    }?;
    std::env::split_paths(&search)
        .map(|folder| folder.join("git"))
        .find(|candidate| {
            std::fs::metadata(candidate)
                .is_ok_and(|metadata| metadata.is_file() && is_executable(&metadata))
        })
}

#[cfg(unix)]
fn is_executable(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_: &std::fs::Metadata) -> bool {
    true
}

/// The version `program` reports, such as `2.47.1`, or why it could not be run.
pub fn version(program: &Path) -> Result<String> {
    let mut command = Command::new(program);
    login_environment(&mut command)?;
    let output = command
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
    reported_version(&text, program)
}

/// The oldest Git the app works with: merging and pulling with `--autostash` came in 2.27.
pub const OLDEST_GIT: [u32; 3] = [2, 27, 0];

/// What keeps the Git program from being used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitProblem {
    /// It can't be run, or it is not Git; why, in words.
    Unusable(String),
    /// It is older than [`OLDEST_GIT`]; its version as it reports it.
    TooOld(String),
}

/// Runs `program version` in `root` the way every command runs, written to `console` under
/// `label`, and gives the version the program reports, such as `2.47.1`, or what keeps it
/// from being used.
pub fn check_git(
    program: &Path,
    root: &Path,
    label: &str,
    console: &Console,
) -> Result<String, GitProblem> {
    let command = GitCommand::new(root).arg("version");
    let unusable = |error: anyhow::Error| GitProblem::Unusable(format!("{error:#}"));
    let output = match run_watched(program, &command, label, console, None, None) {
        Ok(output) => output.expect("a command nobody can stop runs to its end"),
        Err(error) => {
            // Nothing ran to print why, so the console tells it.
            let reason = format!("{error:#}");
            console.push(ConsoleLine::Output {
                stream: Stream::Stderr,
                text: reason.clone(),
            });
            return Err(GitProblem::Unusable(reason));
        }
    };
    let output = output.check(&command).map_err(unusable)?;
    let version = reported_version(&output.stdout, program).map_err(unusable)?;
    if version_numbers(&version) < OLDEST_GIT {
        return Err(GitProblem::TooOld(version));
    }
    Ok(version)
}

/// The version in what `git version` printed, such as `2.47.1 (Apple Git-155)`.
fn reported_version(printed: &str, program: &Path) -> Result<String> {
    let printed = printed.trim();
    printed
        .strip_prefix("git version ")
        .map(str::to_owned)
        .with_context(|| format!("{} is not Git: it says {printed:?}", program.display()))
}

/// The numbers a version starts with, such as `[2, 47, 1]` for `2.47.1.windows.1`; the ones
/// it leaves out count as 0.
pub fn version_numbers(version: &str) -> [u32; 3] {
    let mut numbers = [0; 3];
    let first = version.split_whitespace().next().unwrap_or_default();
    for (number, part) in numbers.iter_mut().zip(first.split('.')) {
        match part.parse() {
            Ok(value) => *number = value,
            Err(_) => break,
        }
    }
    numbers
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

/// Receives the progress lines a command prints, such as `Receiving objects:  12%`, from the
/// threads that read its output.
pub type Progress = Arc<dyn Fn(&str) + Send + Sync>;

/// Runs `command`, writing it and its output to `console` as it goes.
pub fn run(command: &GitCommand, repo_name: &str, console: &Console) -> Result<Output> {
    Ok(run_watched(
        &program_for(&command.root),
        command,
        repo_name,
        console,
        None,
        None,
    )?
    .expect("a command nobody can stop runs to its end"))
}

/// Runs `command` like [`run`], telling `progress` each progress line as git prints it, and
/// stops git when `cancel` is raised, giving `None` then.
pub fn run_with_progress(
    command: &GitCommand,
    repo_name: &str,
    console: &Console,
    progress: Progress,
    cancel: &AtomicBool,
) -> Result<Option<Output>> {
    run_watched(
        &program_for(&command.root),
        command,
        repo_name,
        console,
        Some(progress),
        Some(cancel),
    )
}

fn run_watched(
    program: &Path,
    command: &GitCommand,
    repo_name: &str,
    console: &Console,
    progress: Option<Progress>,
    cancel: Option<&AtomicBool>,
) -> Result<Option<Output>> {
    let started = Instant::now();
    console.push(ConsoleLine::Command {
        repo: repo_name.to_owned(),
        text: command.display(),
    });
    let mut process = Command::new(program);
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
    login_environment(&mut process)?;
    base_environment(&mut process);
    for (key, value) in EXTRA_ENVIRONMENT.lock().iter() {
        process.env(key, value);
    }
    for (key, value) in &command.env {
        process.env(key, value);
    }
    let mut child = process
        .spawn()
        .with_context(|| format!("{} can be started", program.display()))?;
    if let Some(input) = &command.stdin {
        let mut stdin = child.stdin.take().expect("stdin is piped");
        stdin.write_all(input).context("git reads its input")?;
    }
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    let (output_console, error_console) = (console.clone(), console.clone());
    let output_progress = progress.clone();
    let output = std::thread::spawn(move || {
        read_lines(
            stdout,
            Stream::Stdout,
            &output_console,
            output_progress.as_deref(),
        )
    });
    let errors = std::thread::spawn(move || {
        read_lines(stderr, Stream::Stderr, &error_console, progress.as_deref())
    });
    let status = match cancel {
        None => child.wait().context("git finishes")?,
        Some(cancel) => loop {
            if cancel.load(Ordering::Relaxed) {
                child.kill().context("git can be stopped")?;
                child.wait().context("git stops")?;
                console.push(ConsoleLine::Finished {
                    code: -1,
                    duration: started.elapsed(),
                });
                return Ok(None);
            }
            if let Some(status) = child.try_wait().context("git can be watched")? {
                break status;
            }
            std::thread::sleep(Duration::from_millis(30));
        },
    };
    let out = output.join().expect("the stdout reader finishes");
    let err = errors.join().expect("the stderr reader finishes");
    let code = status.code().unwrap_or(-1);
    console.push(ConsoleLine::Finished {
        code,
        duration: started.elapsed(),
    });
    Ok(Some(Output {
        code,
        stdout: out,
        stderr: err,
    }))
}

/// Collects a stream while echoing it to the console line by line. A line that a carriage
/// return ends on its own is progress that the next one replaces: it goes to `progress`
/// instead of the console.
fn read_lines(
    stream: impl Read,
    kind: Stream,
    console: &Console,
    progress: Option<&(dyn Fn(&str) + Send + Sync)>,
) -> String {
    let mut reader = BufReader::new(stream);
    let mut all = Vec::new();
    let mut line: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut after_return = false;
    let finish = |line: &[u8]| {
        let text = String::from_utf8_lossy(line);
        if !text.is_empty() {
            console.push(ConsoleLine::Output {
                stream: kind,
                text: text.into_owned(),
            });
        }
    };
    let report = |line: &[u8]| {
        let text = String::from_utf8_lossy(line);
        if let Some(progress) = progress
            && !text.trim().is_empty()
        {
            progress(text.trim());
        }
    };
    loop {
        let read = reader.read(&mut chunk).unwrap_or(0);
        if read == 0 {
            break;
        }
        all.extend_from_slice(&chunk[..read]);
        for &byte in &chunk[..read] {
            if std::mem::take(&mut after_return) {
                if byte == b'\n' {
                    finish(&line);
                    line.clear();
                    continue;
                }
                report(&line);
                line.clear();
            }
            match byte {
                b'\n' => {
                    finish(&line);
                    line.clear();
                }
                b'\r' => after_return = true,
                _ => line.push(byte),
            }
        }
    }
    finish(&line);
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

    #[test]
    fn reads_the_numbers_a_version_starts_with() {
        assert_eq!(version_numbers("2.50.1 (Apple Git-155)"), [2, 50, 1]);
        assert_eq!(version_numbers("2.47.1.windows.1"), [2, 47, 1]);
        assert_eq!(version_numbers("2.27"), [2, 27, 0]);
        assert!(version_numbers("2.26.2") < OLDEST_GIT);
        assert!(version_numbers("2.27.0") >= OLDEST_GIT);
        assert!(version_numbers("3.0") >= OLDEST_GIT);
    }

    #[test]
    fn checks_git_where_the_console_shows_it() {
        let directory = tempfile::tempdir().unwrap();
        let console = Console::default();
        let version = check_git(Path::new("git"), directory.path(), "demo", &console).unwrap();
        assert!(version_numbers(&version) >= OLDEST_GIT, "{version}");
        let lines = console.lines(0..console.len());
        assert!(
            matches!(&lines[0].1, ConsoleLine::Command { repo, text } if repo == "demo" && text == "git version"),
            "{lines:?}"
        );
        assert!(
            matches!(&lines[1].1, ConsoleLine::Output { text, .. } if text.starts_with("git version ")),
            "{lines:?}"
        );

        let console = Console::default();
        let missing = check_git(
            Path::new("/nowhere/git"),
            directory.path(),
            "demo",
            &console,
        )
        .unwrap_err();
        assert!(
            matches!(&missing, GitProblem::Unusable(reason) if reason.contains("/nowhere/git can be started")),
            "{missing:?}"
        );
        let lines = console.lines(0..console.len());
        assert!(
            matches!(&lines[1].1, ConsoleLine::Output { stream: Stream::Stderr, text } if text.contains("/nowhere/git")),
            "the console tells why: {lines:?}"
        );

        let other = check_git(
            Path::new("/bin/echo"),
            directory.path(),
            "demo",
            &Console::default(),
        )
        .unwrap_err();
        assert!(
            matches!(&other, GitProblem::Unusable(reason) if reason.contains("is not Git")),
            "{other:?}"
        );
    }

    #[test]
    fn a_project_can_run_its_own_git() {
        let project = Path::new("/work/legacy-for-program-test");
        let nested = project.join("vendor/lib");
        set_project_program(project, Some(PathBuf::from("/opt/old/bin/git")));
        set_project_program(&nested, Some(PathBuf::from("/opt/nested/bin/git")));
        assert_eq!(
            program_for(&project.join("src")),
            Path::new("/opt/old/bin/git")
        );
        assert_eq!(
            program_for(&nested.join("src")),
            Path::new("/opt/nested/bin/git"),
            "the closest project wins"
        );
        assert_eq!(
            program_for(Path::new("/work/legacy-for-program-test-2")),
            program(),
            "a folder beside it is another project"
        );
        set_project_program(project, None);
        set_project_program(&nested, None);
        assert_eq!(program_for(&project.join("src")), program());
    }

    #[test]
    fn finds_git_on_the_search_path() {
        let found = find_on_path().expect("the tests run with git on the search path");
        assert!(found.ends_with("git"), "{found:?}");
        assert!(found.is_absolute());
    }

    #[test]
    fn progress_that_a_carriage_return_ends_stays_out_of_the_console() {
        let console = Console::default();
        let reported = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = reported.clone();
        let progress = move |line: &str| seen.lock().push(line.to_owned());
        let printed = b"Cloning into 'x'...\nReceiving objects:  50%\rReceiving objects: 100%, done.\nwindows line\r\nlast";
        let all = read_lines(&printed[..], Stream::Stderr, &console, Some(&progress));
        assert_eq!(all, String::from_utf8_lossy(printed));
        assert_eq!(*reported.lock(), ["Receiving objects:  50%"]);
        let lines: Vec<String> = console
            .lines(0..console.len())
            .into_iter()
            .map(|(_, line)| match line {
                ConsoleLine::Output { text, .. } => text,
                other => panic!("{other:?} is not output"),
            })
            .collect();
        assert_eq!(
            lines,
            [
                "Cloning into 'x'...",
                "Receiving objects: 100%, done.",
                "windows line",
                "last"
            ]
        );
    }

    #[test]
    fn a_command_asked_to_stop_gives_nothing() {
        let directory = tempfile::tempdir().unwrap();
        let reported: Progress = Arc::new(|_| {});
        let stopped = run_with_progress(
            &GitCommand::new(directory.path()).args(["init", "-q"]),
            "demo",
            &Console::default(),
            reported,
            &AtomicBool::new(true),
        )
        .unwrap();
        assert!(stopped.is_none());
    }
}
