mod support;

use std::path::Path;
use std::process::Command;

use support::TestRepo;
use vcs::command::Console;
use vcs::signature::{self, Signature};
use vcs::{ObjectId, Repo};

/// A keyring of its own with one signing key, made by the real `gpg`.
struct Keyring {
    home: tempfile::TempDir,
}

impl Keyring {
    fn new() -> Self {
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

    fn path(&self) -> &Path {
        self.home.path()
    }

    fn gpg(&self, args: &[&str]) {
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

/// Commits with a signature from `keyring`, as `git commit -S` makes it.
fn signed_commit(repo: &TestRepo, keyring: &Keyring, message: &str) -> String {
    repo.write("signed.txt", message);
    repo.git(&["add", "-A"]);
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
        .current_dir(repo.path())
        .env("GNUPGHOME", keyring.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", repo.path())
        .output()
        .expect("git can be started");
    assert!(
        output.status.success(),
        "signing failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    repo.git(&["rev-parse", "HEAD"])
}

fn id(hex: &str) -> ObjectId {
    ObjectId::from_hex(hex.as_bytes()).unwrap()
}

#[test]
fn tells_signed_commits_from_unsigned_ones() {
    let keyring = Keyring::new();
    vcs::command::set_environment(vec![
        ("GNUPGHOME".into(), keyring.path().into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
    ]);
    let repo = TestRepo::new();
    repo.write("README.md", "hello\n");
    let plain = repo.commit("docs: start");
    let signed = signed_commit(&repo, &keyring, "feat: signed");

    let opened = Repo::open(repo.path()).unwrap();
    let found = signature::read(&opened, &[id(&signed), id(&plain)], &Console::default()).unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].0, id(&signed), "in the order asked");
    match &found[0].1 {
        Signature::Verified {
            signer,
            fingerprint,
        } => {
            assert_eq!(signer, "Signer <signer@example.com>");
            assert_eq!(fingerprint.len(), 40, "{fingerprint}");
        }
        other => panic!("the signature is good: {other:?}"),
    }
    assert_eq!(found[1], (id(&plain), Signature::Unsigned));
    assert!(
        signature::read(&opened, &[], &Console::default())
            .unwrap()
            .is_empty()
    );
}
