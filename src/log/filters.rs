use std::path::Path;
use std::sync::Arc;

use anyhow::{Context as _, Result};
use regex::RegexBuilder;
use vcs::ObjectId;

use super::model::LogData;

/// What the user narrowed the log down to. Empty fields don't filter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogFilters {
    pub text: String,
    pub regex: bool,
    pub match_case: bool,
    /// Branch and tag names as the log shows them: `HEAD`, `main`, `origin/main`, `v1.0`.
    pub branches: Vec<String>,
    /// Author emails.
    pub users: Vec<String>,
    /// Earliest author time, in seconds.
    pub since: Option<i64>,
    /// Paths from the project folder.
    pub paths: Vec<String>,
}

impl LogFilters {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
            && self.branches.is_empty()
            && self.users.is_empty()
            && self.since.is_none()
            && self.paths.is_empty()
    }
}

/// Which nodes of `data` pass `filters`, or `None` when nothing filters.
pub fn matching_nodes(
    data: &LogData,
    repos: &[Arc<vcs::Repo>],
    project_root: &Path,
    filters: &LogFilters,
) -> Result<Option<Vec<bool>>> {
    if filters.is_empty() {
        return Ok(None);
    }
    let count = data.nodes.len();
    let mut keep = if filters.branches.is_empty() {
        vec![true; count]
    } else {
        let tips: Vec<u32> = branch_tips(data, &filters.branches);
        data.dag.reachable(&tips)
    };

    if !filters.users.is_empty() {
        let users: Vec<String> = filters
            .users
            .iter()
            .map(|user| user.to_lowercase())
            .collect();
        for (node, kept) in keep.iter_mut().enumerate() {
            if *kept {
                let (_, commit) = data.commit(node as u32);
                *kept = users.contains(&commit.author.email.to_lowercase());
            }
        }
    }

    if let Some(since) = filters.since {
        for (node, kept) in keep.iter_mut().enumerate() {
            if *kept {
                *kept = data.commit(node as u32).1.author_time >= since;
            }
        }
    }

    let text = filters.text.trim();
    if !text.is_empty() {
        let matcher = TextMatcher::new(text, filters.regex, filters.match_case)?;
        let mut unsure: Vec<Vec<(u32, ObjectId)>> = vec![Vec::new(); data.repos.len()];
        for (node, kept) in keep.iter_mut().enumerate() {
            if !*kept {
                continue;
            }
            let (repo, commit) = data.commit(node as u32);
            if matcher.matches_hash(&commit.id) || matcher.matches(commit.subject) {
                continue;
            }
            *kept = false;
            unsure[repo].push((node as u32, commit.id));
        }
        // Subjects did not match: the rest of the message may.
        for (repo, candidates) in unsure.into_iter().enumerate() {
            if candidates.is_empty() {
                continue;
            }
            let ids: Vec<ObjectId> = candidates.iter().map(|(_, id)| *id).collect();
            let found = vcs::search::messages_matching(&repos[repo], &ids, &|message| {
                matcher.matches(message)
            })?;
            for ((node, _), found) in candidates.into_iter().zip(found) {
                if found {
                    keep[node as usize] = true;
                }
            }
        }
    }

    if !filters.paths.is_empty() {
        let mut per_repo: Vec<Vec<String>> = vec![Vec::new(); repos.len()];
        for path in &filters.paths {
            let absolute = project_root.join(path);
            for (index, repo) in repos.iter().enumerate() {
                if let Ok(relative) = absolute.strip_prefix(repo.root()) {
                    per_repo[index].push(relative.to_string_lossy().into_owned());
                }
            }
        }
        let mut candidates: Vec<Vec<(u32, ObjectId)>> = vec![Vec::new(); repos.len()];
        for (node, kept) in keep.iter_mut().enumerate() {
            if !*kept {
                continue;
            }
            let (repo, commit) = data.commit(node as u32);
            *kept = false;
            if !per_repo[repo].is_empty() {
                candidates[repo].push((node as u32, commit.id));
            }
        }
        for (repo, candidates) in candidates.into_iter().enumerate() {
            if candidates.is_empty() {
                continue;
            }
            let ids: Vec<ObjectId> = candidates.iter().map(|(_, id)| *id).collect();
            let touched = vcs::search::commits_touching(&repos[repo], &ids, &per_repo[repo])?;
            for ((node, _), touched) in candidates.into_iter().zip(touched) {
                keep[node as usize] = touched;
            }
        }
    }
    Ok(Some(keep))
}

/// The nodes the named branches and tags point at, in every repository that has them.
fn branch_tips(data: &LogData, names: &[String]) -> Vec<u32> {
    let mut tips = Vec::new();
    for (repo, history) in data.repos.iter().enumerate() {
        let refs = &history.refs;
        for name in names {
            let target = if name == "HEAD" {
                refs.head.target()
            } else {
                refs.branch(name)
                    .map(|branch| branch.target)
                    .or_else(|| refs.remote_branch(name).map(|branch| branch.target))
                    .or_else(|| {
                        refs.tags
                            .iter()
                            .find(|tag| &tag.name == name)
                            .map(|tag| tag.target)
                    })
            };
            if let Some(node) = target.and_then(|target| data.node_of(repo, &target)) {
                tips.push(node);
            }
        }
    }
    tips
}

/// Matches commit text and hashes the way the text filter asks.
pub struct TextMatcher {
    regex: regex::Regex,
    hash_prefix: Option<String>,
}

impl TextMatcher {
    pub fn new(text: &str, regex: bool, match_case: bool) -> Result<Self> {
        let pattern = if regex {
            text.to_owned()
        } else {
            regex::escape(text)
        };
        let compiled = RegexBuilder::new(&pattern)
            .case_insensitive(!match_case)
            .build()
            .with_context(|| format!("{text} is not a valid regular expression"))?;
        let hash_prefix = (text.len() >= 4
            && text.chars().all(|character| character.is_ascii_hexdigit()))
        .then(|| text.to_ascii_lowercase());
        Ok(Self {
            regex: compiled,
            hash_prefix,
        })
    }

    pub fn matches(&self, text: &str) -> bool {
        self.regex.is_match(text)
    }

    pub fn matches_hash(&self, id: &ObjectId) -> bool {
        self.hash_prefix
            .as_ref()
            .is_some_and(|prefix| id.to_hex().to_string().starts_with(prefix.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_matches_case_and_regex_options() {
        let plain = TextMatcher::new("Login", false, false).unwrap();
        assert!(plain.matches("fix: login page"));
        assert!(!plain.matches("fix: log in page"));
        let cased = TextMatcher::new("Login", false, true).unwrap();
        assert!(!cased.matches("fix: login page"));
        let dotted = TextMatcher::new("a.c", false, false).unwrap();
        assert!(!dotted.matches("abc"));
        let regex = TextMatcher::new("^fix\\((ui|auth)\\)", true, false).unwrap();
        assert!(regex.matches("fix(auth): token"));
        assert!(!regex.matches("feat(auth): token"));
        assert!(TextMatcher::new("(", true, false).is_err());
    }

    #[test]
    fn hex_text_also_matches_hash_prefixes() {
        let id = ObjectId::from_hex(b"33f7da90d0aa11223344556677889900aabbccdd").unwrap();
        assert!(
            TextMatcher::new("33F7da", false, false)
                .unwrap()
                .matches_hash(&id)
        );
        assert!(
            !TextMatcher::new("33f", false, false)
                .unwrap()
                .matches_hash(&id)
        );
        assert!(
            !TextMatcher::new("fix", false, false)
                .unwrap()
                .matches_hash(&id)
        );
    }
}
