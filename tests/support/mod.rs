#![allow(dead_code)]

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

/// A repository with a realistic history, made with the real `git` executable.
pub struct Fixture {
    pub dir: TempDir,
    /// The folder of the settings the app keeps while it runs on the fixture.
    settings: TempDir,
    clock: Cell<i64>,
    author: Cell<usize>,
}

pub const GO_SERVICE_PATH: &str = "services/testenv/goservice.go";

const GO_SERVICE_BEFORE: &str = r#"package testenv

import (
	"net"
	"net/http"
	"net/http/httptest"
	"strconv"
	"testing"

	"example.com/services/itm/internal/app"
	"example.com/services/itm/internal/config"
)

// GoService runs the service against fake dependencies.
type GoService struct {
	URL string
	App *app.App
}

// StartGoOn starts the service with the settings the test changes.
func (e *Env) StartGoOn(t testing.TB, configure ...func(*config.Config)) *GoService {
	cfg := &config.Config{
		FeishuOpenBaseURL: e.FeishuURL,
		AIProvider:        "openai",
		AIEndpoint:        e.ModelURL + "/v1/chat/completions",
		AIAPIKey:          "compare-model-key",
		AIModel:           "compare-model",
		WorkerConcurrency: 2,
	}
	for _, change := range configure {
		change(cfg)
	}
	a := app.New(cfg)
	server := httptest.NewServer(a.Handler())
	t.Cleanup(server.Close)
	return &GoService{URL: server.URL, App: a}
}

func splitAddr(t testing.TB, addr string) (string, int) {
	host, port, err := net.SplitHostPort(addr)
	if err != nil {
		t.Fatalf("split %s: %v", addr, err)
	}
	number, err := strconv.Atoi(port)
	if err != nil {
		t.Fatalf("port %s: %v", port, err)
	}
	return host, number
}

func get(t testing.TB, url string) *http.Response {
	response, err := http.Get(url)
	if err != nil {
		t.Fatal(err)
	}
	return response
}
"#;

const GO_SERVICE_AFTER: &str = r#"package testenv

import (
	"net"
	"net/http"
	"net/http/httptest"
	"strconv"
	"sync"
	"testing"

	"example.com/services/itm/internal/app"
	"example.com/services/itm/internal/config"
)

// GoService runs the service against fake dependencies.
type GoService struct {
	URL string
	App *app.App
}

// StartGoOn starts the service with the settings the test changes.
func (e *Env) StartGoOn(t testing.TB, configure ...func(*config.Config)) *GoService {
	cfg := &config.Config{
		FeishuOpenBaseURL: e.FeishuURL,
		AIProvider:        "openai",
		AIEndpoint:        e.ModelURL + ModelPath,
		AIAPIKey:          ModelKey,
		AIModel:           ModelName,
		WorkerConcurrency: 2,
	}
	for _, change := range configure {
		change(cfg)
	}
	a := app.New(cfg)
	server := httptest.NewServer(a.Handler())
	t.Cleanup(server.Close)
	return &GoService{URL: server.URL, App: a}
}

// StartWorker runs the service's worker beside the server until the test ends.
func (s *GoService) StartWorker(t testing.TB) {
	var group sync.WaitGroup
	group.Add(1)
	go func() {
		defer group.Done()
		s.App.RunWorker()
	}()
	t.Cleanup(group.Wait)
}

func splitAddr(t testing.TB, addr string) (string, int) {
	host, port, err := net.SplitHostPort(addr)
	if err != nil {
		t.Fatalf("split %s: %v", addr, err)
	}
	number, err := strconv.Atoi(port)
	if err != nil {
		t.Fatalf("port %s: %v", port, err)
	}
	return host, number
}

func get(t testing.TB, url string) *http.Response {
	response, err := http.Get(url)
	if err != nil {
		t.Fatal(err)
	}
	return response
}
"#;

const AUTHORS: [(&str, &str); 3] = [
    ("Kirk Lin", "kirk@example.com"),
    ("张三", "zhangsan@example.com"),
    ("李四", "lisi@example.com"),
];

impl Fixture {
    fn blank() -> Self {
        Self {
            dir: tempfile::tempdir().expect("a temporary folder can be created"),
            settings: tempfile::tempdir().expect("a temporary folder can be created"),
            clock: Cell::new(chrono::Utc::now().timestamp() - 86_400 * 9),
            author: Cell::new(0),
        }
    }

    /// Where the app keeps its settings while it runs on this fixture.
    pub fn settings_file(&self) -> PathBuf {
        self.settings.path().join("settings.json")
    }

    fn configure(&self) {
        self.git(&["config", "commit.gpgsign", "false"]);
        self.git(&["config", "tag.gpgsign", "false"]);
        self.git(&["config", "core.autocrlf", "false"]);
        self.git(&["config", "user.name", AUTHORS[0].0]);
        self.git(&["config", "user.email", AUTHORS[0].1]);
    }

    pub fn empty() -> Self {
        let fixture = Self::blank();
        fixture.git(&["init", "-q", "-b", "main"]);
        fixture.configure();
        fixture
    }

    /// A folder holding two repositories, `api` and `web`, with a commit each.
    pub fn two_repositories() -> Self {
        let fixture = Self::blank();
        for name in ["api", "web"] {
            fixture.git(&["init", "-q", "-b", "main", name]);
            for (key, value) in [
                ("commit.gpgsign", "false"),
                ("tag.gpgsign", "false"),
                ("core.autocrlf", "false"),
                ("user.name", AUTHORS[0].0),
                ("user.email", AUTHORS[0].1),
            ] {
                fixture.git(&["-C", name, "config", key, value]);
            }
            fixture.write(&format!("{name}/README.md"), "# Notes\n");
            fixture.git(&["-C", name, "add", "-A"]);
            fixture.git(&["-C", name, "commit", "-q", "-m", "chore: start"]);
        }
        fixture
    }

    /// A small history pushed to a bare repository, which the fixture tracks as `origin`.
    pub fn with_origin() -> (Self, Origin) {
        let fixture = Self::empty();
        fixture.commit("README.md", "hello", "chore: initialize the project");
        fixture.commit(
            "src/main.rs",
            "fn main() {}",
            "feat: add the command line entry",
        );
        let origin = Origin {
            dir: tempfile::tempdir().expect("a temporary folder can be created"),
        };
        let path = origin
            .path()
            .to_str()
            .expect("temporary paths are plain text");
        fixture.git(&["init", "-q", "--bare", "-b", "main", path]);
        fixture.git(&["remote", "add", "origin", path]);
        fixture.git(&["push", "-q", "-u", "origin", "main"]);
        (fixture, origin)
    }

    /// Another clone of `origin`, for commits that reach it from someone else.
    pub fn clone_of(origin: &Origin) -> Self {
        let fixture = Self::blank();
        let path = origin
            .path()
            .to_str()
            .expect("temporary paths are plain text");
        fixture.git(&["clone", "-q", path, "."]);
        fixture.configure();
        fixture.by(1);
        fixture
    }
}

/// Project folders under `parent` the way a developer's look: repositories on different
/// branches, a folder holding two repositories, and one that was deleted. Returned in that
/// order, the deleted one last.
pub fn named_projects(parent: &Path) -> Vec<PathBuf> {
    let parent = parent.canonicalize().expect("the parent folder exists");
    let git = |folder: &Path, args: &[&str]| {
        let status = Command::new("git")
            .args(["-c", "user.name=Kirk", "-c", "user.email=kirk@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(folder)
            .status()
            .expect("git runs");
        assert!(
            status.success(),
            "git {args:?} works in {}",
            folder.display()
        );
    };
    let repository = |folder: &Path, branch: &str| {
        std::fs::create_dir_all(folder).expect("the folder can be created");
        git(folder, &["init", "-q", "-b", "main"]);
        std::fs::write(folder.join("README.md"), "# Notes\n").expect("the file can be written");
        git(folder, &["add", "-A"]);
        git(folder, &["commit", "-q", "-m", "chore: start"]);
        if branch != "main" {
            git(folder, &["switch", "-q", "-c", branch]);
        }
    };
    let payments = parent.join("payments-service");
    repository(&payments, "main");
    let mobile = parent.join("mobile-app");
    repository(&mobile, "feat/onboarding");
    let site = parent.join("官网改版");
    repository(&site, "main");
    let tokens = parent.join("design-tokens");
    repository(&tokens, "fix/dark-colors");
    let services = parent.join("services");
    repository(&services.join("api"), "main");
    repository(&services.join("web"), "main");
    let gone = parent.join("old-prototype");
    vec![payments, mobile, site, tokens, services, gone]
}

/// What `src/lib.rs` holds where [`Fixture::stopped_merge`]'s branches part.
pub const MERGE_BASE: &str =
    "fn first() {}\nfn second() {}\nfn third() {}\nfn fourth() {}\nfn fifth() {}\n";

impl Fixture {
    /// `main` merging `topic`, stopped where both changed `second` in `src/lib.rs` while
    /// `topic` alone changed `fifth`, and where `main` changed `notes.txt` that `topic`
    /// deleted.
    pub fn stopped_merge() -> Self {
        let fixture = Self::empty();
        fixture.write("src/lib.rs", MERGE_BASE);
        fixture.write("notes.txt", "remember the milk\n");
        fixture.git(&["add", "-A"]);
        fixture.git(&["commit", "-q", "-m", "feat: start the library"]);
        fixture.git(&["switch", "-q", "-c", "topic"]);
        fixture.write(
            "src/lib.rs",
            &MERGE_BASE
                .replace("second()", "second_topic()")
                .replace("fifth()", "fifth_topic()"),
        );
        fixture.git(&["rm", "-q", "notes.txt"]);
        fixture.git(&["commit", "-q", "-am", "refactor: rename on topic"]);
        fixture.git(&["switch", "-q", "main"]);
        fixture.write(
            "src/lib.rs",
            &MERGE_BASE.replace("second()", "second_main()"),
        );
        fixture.write("notes.txt", "remember the milk and eggs\n");
        fixture.git(&["commit", "-q", "-am", "refactor: rename on main"]);
        fixture.git_stopping(&["merge", "topic"]);
        fixture
    }
}

/// A GnuPG keyring of its own with one signing key for `signer@example.com`, made by the
/// real `gpg`.
pub struct Keyring {
    home: TempDir,
}

impl Keyring {
    pub fn new() -> Self {
        // The agent's socket goes in this folder, whose path must stay short.
        let home = tempfile::Builder::new()
            .prefix("gpg")
            .tempdir_in("/tmp")
            .expect("a folder for the keyring can be made");
        let keyring = Self { home };
        keyring.gpg(&[
            "--batch",
            "--pinentry-mode",
            "loopback",
            "--passphrase",
            "",
            "--quick-gen-key",
            "Signer <signer@example.com>",
            "ed25519",
            "sign",
            "never",
        ]);
        keyring
    }

    pub fn path(&self) -> &Path {
        self.home.path()
    }

    pub fn gpg(&self, args: &[&str]) -> String {
        let output = Command::new("gpg")
            .arg("--homedir")
            .arg(self.path())
            .args(args)
            .output()
            .expect("gpg can be started");
        assert!(
            output.status.success(),
            "gpg {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// The id of the signing key, as `gpg` lists it.
    pub fn key_id(&self) -> String {
        let listing = self.gpg(&["--list-secret-keys", "--with-colons", "--fixed-list-mode"]);
        vcs::gpg::read_signing_keys(listing.as_bytes())
            .expect("gpg lists its keys")
            .into_iter()
            .next()
            .expect("the keyring has a signing key")
            .id
    }

    /// Lets the commands the app runs find this keyring.
    pub fn use_for_app(&self) {
        vcs::command::set_environment(vec![("GNUPGHOME".into(), self.path().into())]);
    }
}

impl Drop for Keyring {
    fn drop(&mut self) {
        Command::new("gpgconf")
            .arg("--homedir")
            .arg(self.path())
            .args(["--kill", "gpg-agent"])
            .output()
            .ok();
    }
}

impl Fixture {
    /// Commits everything in the working tree, signed with the key of `keyring`.
    pub fn signed_commit(&self, keyring: &Keyring, message: &str) -> String {
        self.advance(600);
        self.git(&["add", "-A"]);
        let (name, email) = AUTHORS[self.author.get()];
        let date = format!("{} +0800", self.clock.get());
        let output = Command::new("git")
            .args([
                "-c",
                "user.signingkey=signer@example.com",
                "-c",
                "gpg.program=gpg",
                "commit",
                "-q",
                "-S",
                "-m",
                message,
            ])
            .current_dir(self.dir.path())
            .env("GIT_AUTHOR_NAME", name)
            .env("GIT_AUTHOR_EMAIL", email)
            .env("GIT_COMMITTER_NAME", name)
            .env("GIT_COMMITTER_EMAIL", email)
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", self.dir.path())
            .env("GNUPGHOME", keyring.path())
            .output()
            .expect("git can be started");
        assert!(
            output.status.success(),
            "the signed commit failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        self.git(&["rev-parse", "HEAD"])
    }
}

/// A bare repository standing in for a server.
pub struct Origin {
    pub dir: TempDir,
}

impl Origin {
    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// What `reference` points to on the remote, or nothing when it doesn't exist.
    pub fn resolve(&self, reference: &str) -> Option<String> {
        let output = Command::new("git")
            .args(["rev-parse", "--verify", "--quiet", reference])
            .current_dir(self.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", self.path())
            .output()
            .expect("git can be started");
        output.status.success().then(|| {
            String::from_utf8(output.stdout)
                .unwrap()
                .trim_end()
                .to_owned()
        })
    }
}

impl Fixture {
    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    fn run_git(&self, args: &[&str]) -> std::process::Output {
        let (name, email) = AUTHORS[self.author.get()];
        let date = format!("{} +0800", self.clock.get());
        Command::new("git")
            .args(args)
            .current_dir(self.dir.path())
            .env("GIT_AUTHOR_NAME", name)
            .env("GIT_AUTHOR_EMAIL", email)
            .env("GIT_COMMITTER_NAME", name)
            .env("GIT_COMMITTER_EMAIL", email)
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", self.dir.path())
            .output()
            .expect("git can be started")
    }

    pub fn git(&self, args: &[&str]) -> String {
        let output = self.run_git(args);
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap()
            .trim_end()
            .to_owned()
    }

    /// Runs git where it is meant to stop with an error, such as a merge with conflicts.
    pub fn git_stopping(&self, args: &[&str]) {
        let output = self.run_git(args);
        assert!(!output.status.success(), "git {args:?} was meant to stop");
    }

    pub fn write(&self, relative: &str, content: &str) {
        let path = self.dir.path().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    pub fn advance(&self, seconds: i64) {
        self.clock.set(self.clock.get() + seconds);
    }

    pub fn by(&self, author: usize) {
        self.author.set(author % AUTHORS.len());
    }

    pub fn commit(&self, file: &str, line: &str, message: &str) -> String {
        self.advance(2_400 + (message.len() as i64 * 97) % 3_600);
        let path = self.dir.path().join(file);
        let mut content = std::fs::read_to_string(&path).unwrap_or_default();
        content.push_str(line);
        content.push('\n');
        self.write(file, &content);
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// A project history with feature branches merged into main, an unmerged branch,
    /// release tags and a remote branch the local main is ahead of.
    pub fn project() -> Self {
        let repo = Self::empty();
        let mut step = 0usize;
        let mut next = |repo: &Fixture, file: &str, message: &str| {
            repo.by(step);
            step += 1;
            repo.commit(file, &format!("line {step}"), message)
        };
        next(&repo, "README.md", "chore: initialize the project");
        next(&repo, "src/main.rs", "feat: add the command line entry");
        repo.write(GO_SERVICE_PATH, GO_SERVICE_BEFORE);
        next(
            &repo,
            "src/config.rs",
            "feat(config): read settings from the home folder",
        );
        repo.write(GO_SERVICE_PATH, GO_SERVICE_AFTER);
        next(
            &repo,
            "src/main.rs",
            "fix: exit with an error code when the config is broken",
        );
        repo.git(&["tag", "-a", "v0.1.0", "-m", "first release"]);
        for (branch, messages) in [
            (
                "feat/login",
                &[
                    "feat(auth): 添加飞书登录",
                    "feat(auth): 记住上次登录的账号",
                    "test(auth): cover the expired token case",
                ][..],
            ),
            (
                "feat/search",
                &[
                    "feat(search): index commit subjects",
                    "perf(search): reuse the parsed query",
                ][..],
            ),
        ] {
            repo.git(&["switch", "-q", "-c", branch]);
            for message in messages {
                next(
                    &repo,
                    &format!("src/{}.rs", branch.trim_start_matches("feat/")),
                    message,
                );
            }
            repo.git(&["switch", "-q", "main"]);
            next(&repo, "src/main.rs", "fix(ui): 修复窄窗口下按钮换行");
            repo.advance(600);
            repo.git(&[
                "merge",
                "-q",
                "--no-ff",
                branch,
                "-m",
                &format!("Merge branch '{branch}'"),
            ]);
        }
        repo.git(&["branch", "-D", "feat/search"]);
        for message in [
            "refactor(stripe): move payments into one service",
            "chore(deps): upgrade dependencies and adapt to stripe 23",
            "feat(ui): adopt the new palette and add the trace view",
            "fix(styles): define global shortcuts as utilities",
        ] {
            next(&repo, "src/payments.rs", message);
        }
        repo.git(&["tag", "v0.2.0"]);
        let remote_point = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&["switch", "-q", "-c", "feat/wechat"]);
        next(&repo, "src/wechat.rs", "feat(wechat): 接入微信支付回调");
        next(
            &repo,
            "src/wechat.rs",
            "fix(wechat): 签名校验失败时返回明确的错误",
        );
        repo.git(&["switch", "-q", "main"]);
        for message in [
            "refactor(ai-elements): migrate to the shared elements",
            "feat(trim): redesign as a friendly feature picker",
            "fix(trim): drop the blank line left by the readme cleanup",
        ] {
            next(&repo, "scripts/trim.ts", message);
        }
        repo.git(&["update-ref", "refs/remotes/origin/main", &remote_point]);
        repo.git(&["remote", "add", "origin", "https://example.com/project.git"]);
        repo.git(&["update-ref", "refs/remotes/origin/main", &remote_point]);
        repo.git(&["update-ref", "refs/remotes/origin/feat/login", "feat/login"]);
        repo.git(&["branch", "--set-upstream-to=origin/main", "main"]);
        repo
    }
}

impl Fixture {
    /// A repository where `other` changed the first line of `list.txt` and the working tree
    /// of `main` changed its last line, so checking `other` out runs into the local change.
    pub fn diverged() -> Self {
        let fixture = Self::empty();
        fixture.write("list.txt", "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n");
        fixture.git(&["add", "-A"]);
        fixture.git(&["commit", "-q", "-m", "start the list"]);
        fixture.git(&["switch", "-q", "-c", "other"]);
        fixture.write("list.txt", "one\n2\n3\n4\n5\n6\n7\n8\n9\n10\n");
        fixture.git(&["commit", "-q", "-am", "spell out the first line"]);
        fixture.git(&["switch", "-q", "main"]);
        fixture.write("list.txt", "1\n2\n3\n4\n5\n6\n7\n8\n9\nten\n");
        fixture
    }

    /// Leaves work in progress in the working tree: edits, a deletion, a staged rename, a
    /// staged new file and two untracked files.
    pub fn edit_working_tree(&self) {
        let main = std::fs::read_to_string(self.path().join("src/main.rs")).unwrap();
        self.write(
            "src/main.rs",
            &format!(
                "// Entry point of the command line.\n{main}fn exit_code() -> i32 {{\n    2\n}}\n"
            ),
        );
        self.write(GO_SERVICE_PATH, &partly_edited_go_service());
        std::fs::remove_file(self.path().join("README.md")).unwrap();
        std::fs::create_dir_all(self.path().join("src/billing")).unwrap();
        self.git(&["mv", "src/payments.rs", "src/billing/payments.rs"]);
        self.write(
            "src/wechat/notify.rs",
            "pub fn verify() -> bool {\n    true\n}\n",
        );
        self.git(&["add", "src/wechat/notify.rs"]);
        self.write("docs/notes.md", "# Notes\n\n- check the signature first\n");
        self.write("scratch.txt", "temporary\n");
    }
}

/// The Go service with two separate edits: one near the top and one near the bottom.
pub fn partly_edited_go_service() -> String {
    GO_SERVICE_AFTER
        .replace(
            "// GoService runs the service against fake dependencies.",
            "// GoService runs the service against fake dependencies and records its calls.",
        )
        .replace(
            "\t\tt.Fatalf(\"port %s: %v\", port, err)",
            "\t\tt.Fatalf(\"parse port %q: %v\", port, err)",
        )
}

/// Runs tasks until `done` holds. Reading history also uses threads of its own, so this
/// waits a little between rounds.
pub fn wait(cx: &mut gpui::VisualTestContext, done: impl Fn(&mut gpui::VisualTestContext) -> bool) {
    for _ in 0..400 {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the view never got there");
}

/// Keeps the configuration of the machine running the tests out of the commands the app
/// runs, as the fixture's own commands do.
pub fn hermetic_git() {
    vcs::command::set_environment(vec![
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
    ]);
}

/// Starts `cx` as the app on the settings in `file`, in Chinese unless they name a language,
/// and without checking remotes in the background, which tests turn on where they need it.
/// The language comes from the settings as the app starts, since it is one for every test
/// the process runs at once.
pub fn start_app(file: PathBuf, cx: &mut gpui::TestAppContext) {
    hermetic_git();
    let mut settings = paralog::settings::SettingsStore::load(file.clone())
        .expect("the settings can be read")
        .settings()
        .clone();
    settings.language.get_or_insert(paralog::i18n::Locale::ZhCn);
    settings.remote.incoming = paralog::settings::IncomingCheck::None;
    std::fs::create_dir_all(file.parent().expect("the settings are in a folder"))
        .expect("the folder of the settings can be made");
    std::fs::write(
        &file,
        serde_json::to_vec(&settings).expect("the settings are JSON"),
    )
    .expect("the settings can be written");
    cx.update(|cx| paralog::init(cx, file));
}

/// Opens `fixture` in a window with Chinese text and waits for its history and changes.
pub fn open_workspace<'a>(
    fixture: &Fixture,
    cx: &'a mut gpui::TestAppContext,
) -> (
    gpui::Entity<paralog::workspace::Workspace>,
    &'a mut gpui::VisualTestContext,
) {
    start_app(fixture.settings_file(), cx);
    let project = cx
        .update(|cx| paralog::project::Project::open(fixture.path(), cx))
        .expect("the fixture opens");
    let (workspace, cx) =
        cx.add_window_view(|window, cx| paralog::workspace::Workspace::new(project, window, cx));
    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            workspace.log().read(cx).snapshot().is_some()
                && workspace.project().read(cx).changes().read(cx).is_loaded()
        })
    });
    (workspace, cx)
}

/// Opens `fixture` like [`open_workspace`] and shows its local changes.
pub fn open_changes<'a>(
    fixture: &Fixture,
    cx: &'a mut gpui::TestAppContext,
) -> (
    gpui::Entity<paralog::workspace::Workspace>,
    &'a mut gpui::VisualTestContext,
) {
    let (workspace, cx) = open_workspace(fixture, cx);
    click("button-tab-changes", cx);
    (workspace, cx)
}

/// Clicks the middle of the element marked `selector`.
pub fn click(selector: impl Into<String>, cx: &mut gpui::VisualTestContext) {
    let selector = selector.into();
    cx.run_until_parked();
    let bounds = cx
        .debug_bounds(Box::leak(selector.clone().into_boxed_str()))
        .unwrap_or_else(|| panic!("{selector} is on screen"));
    cx.simulate_click(bounds.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

/// The titles of the notices on screen, oldest first.
pub fn toast_titles(
    workspace: &gpui::Entity<paralog::workspace::Workspace>,
    cx: &mut gpui::VisualTestContext,
) -> Vec<String> {
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .toasts()
            .read(cx)
            .titles()
            .into_iter()
            .map(|title| title.to_string())
            .collect()
    })
}

/// Waits until no operation runs and the history and the changes are read again.
pub fn settle(
    workspace: &gpui::Entity<paralog::workspace::Workspace>,
    cx: &mut gpui::VisualTestContext,
) {
    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            let project = workspace.project().read(cx);
            project.running().is_none()
                && project.waiting() == 0
                && project.loading().is_none()
                && !project.changes().read(cx).is_refreshing()
        })
    });
}
