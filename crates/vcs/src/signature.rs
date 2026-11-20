use anyhow::{Context as _, Result};

use crate::command::{Console, GitCommand, run_checked};
use crate::{ObjectId, Repo};

/// Why Git doesn't fully trust a signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unverified {
    /// The key is not known to be the signer's.
    UnknownValidity,
    ExpiredSignature,
    ExpiredKey,
    RevokedKey,
    /// The signature can't be checked, such as when the key is missing.
    CannotVerify,
}

/// How a commit is signed, as Git checks it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signature {
    Unsigned,
    /// A good signature from a key that is trusted.
    Verified {
        signer: String,
        fingerprint: String,
    },
    NotVerified {
        reason: Unverified,
        signer: String,
        fingerprint: String,
    },
    /// The signature doesn't match the commit.
    Bad {
        signer: String,
    },
}

impl Signature {
    /// The signature Git describes with the letter `status` of `%G?`, its signer and the
    /// fingerprint of its key.
    fn from_status(status: &str, signer: &str, fingerprint: &str) -> Self {
        let signer = signer.to_owned();
        let fingerprint = fingerprint.to_owned();
        let not_verified = |reason| Signature::NotVerified {
            reason,
            signer: signer.clone(),
            fingerprint: fingerprint.clone(),
        };
        match status {
            "G" => Signature::Verified {
                signer: signer.clone(),
                fingerprint: fingerprint.clone(),
            },
            "U" => not_verified(Unverified::UnknownValidity),
            "X" => not_verified(Unverified::ExpiredSignature),
            "Y" => not_verified(Unverified::ExpiredKey),
            "R" => not_verified(Unverified::RevokedKey),
            "E" => not_verified(Unverified::CannotVerify),
            "B" => Signature::Bad {
                signer: signer.clone(),
            },
            _ => Signature::Unsigned,
        }
    }
}

/// How each of `commits` of `repo` is signed. Reading a signature runs the program that
/// checks it, such as `gpg`, so this is slow for signed commits.
pub fn read(
    repo: &Repo,
    commits: &[ObjectId],
    console: &Console,
) -> Result<Vec<(ObjectId, Signature)>> {
    if commits.is_empty() {
        return Ok(Vec::new());
    }
    let mut listed = String::new();
    for commit in commits {
        listed.push_str(&commit.to_string());
        listed.push('\n');
    }
    let command = GitCommand::new(repo.root())
        .args([
            "-c",
            "log.showSignature=false",
            "log",
            "--no-walk=unsorted",
            "--format=%H%n%G?%n%GS%n%GF",
            "--stdin",
            "--",
        ])
        .stdin(listed);
    let output = run_checked(&command, repo.name(), console)?;
    let lines: Vec<&str> = output.stdout.lines().collect();
    lines
        .chunks(4)
        .filter(|chunk| !chunk[0].is_empty())
        .map(|chunk| {
            let id = ObjectId::from_hex(chunk[0].trim().as_bytes())
                .with_context(|| format!("git names a commit, not {:?}", chunk[0]))?;
            let field = |index: usize| chunk.get(index).copied().unwrap_or("").trim();
            Ok((id, Signature::from_status(field(1), field(2), field(3))))
        })
        .collect()
}
