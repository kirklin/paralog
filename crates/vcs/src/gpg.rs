use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result};

use crate::command::{Console, GitCommand, run, run_checked, tool_environment};

/// A secret key GnuPG can sign with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigningKey {
    /// The long id of the key, such as `4AEE18F83AFDEB23`.
    pub id: String,
    /// The first user id of the key, such as `Kirk Lin <kirk@example.com>`.
    pub user: String,
}

/// How a repository signs its commits, as its Git configuration says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigningConfig {
    /// Commits are signed (`commit.gpgSign`).
    pub sign: bool,
    /// The key they are signed with (`user.signingkey`); without one, Git signs with the key
    /// of the committer.
    pub key: Option<String>,
    /// The program that signs (`gpg.program`).
    pub program: String,
}

/// Reads how repository `root` signs commits, writing the commands to `console` under
/// `label`.
pub fn signing_config(root: &Path, label: &str, console: &Console) -> Result<SigningConfig> {
    let get = |args: &[&str]| -> Result<Option<String>> {
        let command = GitCommand::new(root).args(["config", "--get"]).args(args);
        let output = run(&command, label, console)?;
        // Git says 1 for a setting that isn't there.
        if output.code == 1 {
            return Ok(None);
        }
        let output = output.check(&command)?;
        Ok(Some(output.stdout.trim_end_matches('\n').to_owned()))
    };
    Ok(SigningConfig {
        sign: get(&["--type=bool", "commit.gpgSign"])?.as_deref() == Some("true"),
        key: get(&["user.signingkey"])?,
        program: get(&["gpg.program"])?.unwrap_or_else(|| "gpg".to_owned()),
    })
}

/// The arguments of the `git config` commands that make a repository sign its commits with
/// `key`, or stop signing them when `None`.
pub fn signing_commands(key: Option<&str>) -> Vec<Vec<String>> {
    let config = |name: &str, value: &str| {
        ["config", name, value]
            .into_iter()
            .map(str::to_owned)
            .collect()
    };
    match key {
        Some(key) => vec![
            config("commit.gpgSign", "true"),
            config("user.signingkey", key),
        ],
        None => vec![config("commit.gpgSign", "false")],
    }
}

/// Makes repository `root` sign its commits with `key`, or stop signing them when `None`, in
/// its own configuration.
pub fn set_signing(root: &Path, key: Option<&str>, label: &str, console: &Console) -> Result<()> {
    for args in signing_commands(key) {
        run_checked(&GitCommand::new(root).args(args), label, console)?;
    }
    Ok(())
}

/// The secret keys GnuPG, run as `program`, holds that can sign, in the order it lists them.
pub fn signing_keys(program: &str) -> Result<Vec<SigningKey>> {
    let mut command = Command::new(program);
    tool_environment(&mut command)?;
    let output = command
        .args([
            "--list-secret-keys",
            "--with-colons",
            "--fixed-list-mode",
            "--batch",
            "--no-tty",
        ])
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("{program} can be started"))?;
    anyhow::ensure!(
        output.status.success(),
        "{program} --list-secret-keys failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    read_signing_keys(&output.stdout)
}

/// The keys that can sign in what `gpg --list-secret-keys --with-colons` printed: each
/// secret key whose capabilities include signing and not being disabled, with the first user
/// id after it.
pub fn read_signing_keys(listing: &[u8]) -> Result<Vec<SigningKey>> {
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(b':')
        .has_headers(false)
        .flexible(true)
        .quoting(false)
        .from_reader(listing);
    let mut keys = Vec::new();
    // The id of the last secret key that can sign, until its user id comes.
    let mut waiting: Option<String> = None;
    for record in reader.records() {
        let record = record.context("GnuPG lists its keys in its colon format")?;
        match record.get(0) {
            Some("sec") => {
                let capabilities = record.get(11).unwrap_or_default();
                let can_sign = capabilities.contains(['s', 'S']) && !capabilities.contains('D');
                waiting = can_sign.then(|| record.get(4).unwrap_or_default().to_owned());
            }
            Some("uid") => {
                if let Some(id) = waiting.take() {
                    keys.push(SigningKey {
                        id,
                        user: record.get(9).unwrap_or_default().to_owned(),
                    });
                }
            }
            _ => {}
        }
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_keys_that_can_sign() {
        let listing = "\
sec:u:255:22:4AEE18F83AFDEB23:1700000000:::u:::scESC:::+:::ed25519:::0:
fpr:::::::::1B2C3D4E5F60718293A4B5C64AEE18F83AFDEB23:
grp:::::::::0123456789ABCDEF0123456789ABCDEF01234567:
uid:u::::1700000000::ABCDEF::Kirk Lin <kirk@example.com>::::::::::0:
uid:u::::1700000000::ABCDEF::Kirk <kirk@work.example>::::::::::0:
ssb:u:255:18:5BFF29094BFEFC34:1700000000::::::e:::+:::cv25519::
sec:u:255:22:6CAA3A1A5CBB0D45:1700000000:::u:::eE:::+:::cv25519:::0:
uid:u::::1700000000::ABCDEF::Encrypt Only <only@example.com>::::::::::0:
sec:u:255:22:7DBB4B2B6DCC1E56:1700000000:::u:::scESCD:::+:::ed25519:::0:
uid:u::::1700000000::ABCDEF::Disabled <off@example.com>::::::::::0:
";
        assert_eq!(
            read_signing_keys(listing.as_bytes()).unwrap(),
            [SigningKey {
                id: "4AEE18F83AFDEB23".to_owned(),
                user: "Kirk Lin <kirk@example.com>".to_owned(),
            }]
        );
    }

    #[test]
    fn signing_is_turned_on_with_a_key_and_off_alone() {
        assert_eq!(
            signing_commands(Some("4AEE18F83AFDEB23")),
            [
                ["config", "commit.gpgSign", "true"],
                ["config", "user.signingkey", "4AEE18F83AFDEB23"],
            ]
        );
        assert_eq!(
            signing_commands(None),
            [["config", "commit.gpgSign", "false"]]
        );
    }
}
