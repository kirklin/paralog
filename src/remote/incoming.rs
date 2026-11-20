use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use anyhow::Result;
use rustc_hash::FxHashMap;
use vcs::ObjectId;
use vcs::command::GitCommand;
use vcs::refs::Refs;

use super::askpass::ASKPASS_VARIABLE;
use crate::i18n::{fill, t};
use crate::project::OperationContext;

/// How long after a project opens its remotes are first checked.
pub const FIRST_CHECK: Duration = Duration::from_secs(1);

/// How long the remotes go unchecked after a check.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(20 * 60);

/// Set once git reached a remote for something the user asked for in this run of the app.
static REMOTE_REACHED: AtomicBool = AtomicBool::new(false);

/// Notes that git reached a remote for the user: the credential helpers answered, so the
/// checks in the background let them answer from now on.
pub fn remote_reached() {
    REMOTE_REACHED.store(true, Ordering::Relaxed);
}

/// The commit the branch each local branch tracks is on at its remote, per repository and
/// local branch, as the last check of the remotes found.
pub type RemoteTips = FxHashMap<(usize, String), ObjectId>;

/// `git` with `args` in repository `repo` for a check the user didn't ask for, which never
/// asks the user anything. Credential helpers stay out of it too until git reached a remote
/// for the user, since some of them open windows of their own.
fn quiet(context: &OperationContext, repo: usize, args: &[String]) -> GitCommand {
    let helpers: &[&str] = if REMOTE_REACHED.load(Ordering::Relaxed) {
        &[]
    } else {
        &["-c", "credential.helper="]
    };
    context
        .command(repo, helpers)
        .args(args)
        .env(ASKPASS_VARIABLE, "")
}

/// Fetches from every remote of every repository without asking the user anything. A remote
/// out of reach waits for the next check.
pub fn fetch_quietly(context: &OperationContext) -> Result<()> {
    for (repo, state) in context.repos.iter().enumerate() {
        for remote in &state.refs.remotes {
            let mut args: Vec<String> = [
                "fetch",
                remote.name.as_str(),
                "--recurse-submodules=no",
                "--progress",
                "--prune",
            ]
            .map(str::to_owned)
            .to_vec();
            args.extend(context.fetch_tags.flag().map(str::to_owned));
            context.run(repo, &quiet(context, repo, &args))?;
        }
    }
    Ok(())
}

/// Asks each remote where the branches the local branches track are, without fetching them
/// and without asking the user anything. A remote out of reach waits for the next check.
pub fn list_remote_tips(context: &OperationContext) -> Result<RemoteTips> {
    let mut tips = RemoteTips::default();
    for (repo, state) in context.repos.iter().enumerate() {
        let refs = &state.refs;
        // Per remote, the local branches tracking one of its branches, with that branch's
        // name on the remote.
        let mut tracked: Vec<(&str, Vec<(&str, &str)>)> = Vec::new();
        for branch in &refs.branches {
            let Some(remote_branch) = branch
                .upstream
                .as_deref()
                .and_then(|upstream| refs.remote_branch(upstream))
            else {
                continue;
            };
            let pair = (branch.name.as_str(), remote_branch.name.as_str());
            match tracked
                .iter_mut()
                .find(|(remote, _)| *remote == remote_branch.remote)
            {
                Some((_, pairs)) => pairs.push(pair),
                None => tracked.push((remote_branch.remote.as_str(), vec![pair])),
            }
        }
        for (remote, pairs) in tracked {
            let mut args = vec![
                "ls-remote".to_owned(),
                "--heads".to_owned(),
                remote.to_owned(),
            ];
            args.extend(pairs.iter().map(|(_, name)| format!("refs/heads/{name}")));
            let output = context.run(repo, &quiet(context, repo, &args))?;
            if !output.success() {
                continue;
            }
            for line in output.stdout.lines() {
                let Some((hash, name)) = line.split_once('\t') else {
                    continue;
                };
                let Some(name) = name.strip_prefix("refs/heads/") else {
                    continue;
                };
                let id = ObjectId::from_hex(hash.as_bytes())?;
                for (local, _) in pairs.iter().filter(|(_, remote_name)| *remote_name == name) {
                    tips.insert((repo, (*local).to_owned()), id);
                }
            }
        }
    }
    Ok(tips)
}

/// Whether the branch local branch `name` of repository `repo` tracks moved, at its remote,
/// to a commit that isn't fetched yet.
pub fn not_fetched(tips: &RemoteTips, repo: usize, refs: &Refs, name: &str) -> bool {
    let Some(tip) = tips.get(&(repo, name.to_owned())) else {
        return false;
    };
    refs.branch(name)
        .and_then(|branch| branch.upstream.as_deref())
        .and_then(|upstream| refs.remote_branch(upstream))
        .is_some_and(|remote| remote.target != *tip)
}

/// When `repo` last fetched, in seconds since 1970, from when git wrote what it fetched;
/// `None` when it never did.
pub fn last_fetch(repo: &vcs::Repo) -> Option<i64> {
    let modified = std::fs::metadata(repo.git_dir().join("FETCH_HEAD"))
        .ok()?
        .modified()
        .ok()?;
    Some(modified.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64)
}

/// How the current branches stand against the branches they track, summed over the
/// repositories.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tracking {
    /// Commits to push.
    pub outgoing: u32,
    /// Commits to bring in.
    pub incoming: u32,
    /// The remotes have commits for them that aren't fetched yet.
    pub not_fetched: bool,
    pub last_fetch: Option<i64>,
}

/// A count of commits as an arrow shows it, cut short past 99.
pub fn arrow_count(count: u32) -> String {
    if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    }
}

/// What the arrow of incoming commits says: how many there are, whether the remote has more
/// that aren't fetched yet, and when the repositories last fetched.
pub fn incoming_tooltip(count: u32, not_fetched: bool, last_fetch: Option<i64>) -> String {
    let mut lines = Vec::new();
    if count > 0 {
        lines.push(fill(t().behind_tooltip, &[("count", &count)]));
    }
    if not_fetched {
        lines.push(t().not_fetched_tooltip.to_owned());
    }
    if let Some(time) = last_fetch {
        let time = crate::format::relative_time(time, chrono::Local::now());
        lines.push(fill(t().last_fetch, &[("time", &time)]));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_past_99_are_cut_short() {
        assert_eq!(arrow_count(7), "7");
        assert_eq!(arrow_count(99), "99");
        assert_eq!(arrow_count(100), "99+");
    }
}
