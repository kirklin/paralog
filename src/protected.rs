use regex::Regex;

use crate::settings::ProjectState;

/// The branches protected when the user never changed them.
pub const DEFAULT_PROTECTED: [&str; 2] = ["master", "main"];

/// The branches of a project whose history is not rewritten: their commits are not changed
/// after a push, nor force-pushed over.
#[derive(Clone, Debug, Default)]
pub struct ProtectedBranches {
    patterns: Vec<Regex>,
}

impl ProtectedBranches {
    pub fn new(patterns: &[String]) -> Self {
        Self {
            patterns: patterns
                .iter()
                .filter_map(|pattern| Regex::new(&format!("^(?:{pattern})$")).ok())
                .collect(),
        }
    }

    /// The protected branches of the project `state` describes.
    pub fn of(state: &ProjectState) -> Self {
        Self::new(&patterns(state))
    }

    /// Whether branch `name` is protected; a remote branch is named without its remote.
    pub fn matches(&self, name: &str) -> bool {
        self.patterns.iter().any(|pattern| pattern.is_match(name))
    }
}

/// The patterns of the protected branches of the project `state` describes.
pub fn patterns(state: &ProjectState) -> Vec<String> {
    match &state.protected_branches {
        Some(patterns) => patterns.clone(),
        None => DEFAULT_PROTECTED
            .iter()
            .map(|name| (*name).to_owned())
            .collect(),
    }
}

/// The patterns written in `text`, separated by semicolons.
pub fn parse(text: &str) -> Vec<String> {
    text.split(';')
        .map(str::trim)
        .filter(|pattern| !pattern.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn join(patterns: &[String]) -> String {
    patterns.join(";")
}

/// The first pattern of `patterns` that isn't a regular expression, and why.
pub fn invalid(patterns: &[String]) -> Option<(String, String)> {
    patterns.iter().find_map(|pattern| {
        Regex::new(&format!("^(?:{pattern})$"))
            .err()
            .map(|error| (pattern.clone(), first_line(&error.to_string())))
    })
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| line.starts_with("error:"))
        .map(|line| line.trim_start_matches("error:").trim().to_owned())
        .unwrap_or_else(|| text.lines().next().unwrap_or_default().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_whole_branch_names() {
        let protected = ProtectedBranches::new(&parse(" main ; release/.*;"));
        assert!(protected.matches("main"));
        assert!(protected.matches("release/2.0"));
        assert!(!protected.matches("main-fix"), "the whole name must match");
        assert!(!protected.matches("my/main"));
        assert!(!protected.matches("master"));
        let either = ProtectedBranches::new(&["dev|stage".to_owned()]);
        assert!(either.matches("dev") && either.matches("stage"));
        assert!(!either.matches("develop"));
    }

    #[test]
    fn protects_master_and_main_until_changed() {
        let mut state = ProjectState::default();
        assert_eq!(patterns(&state), ["master", "main"]);
        state.protected_branches = Some(Vec::new());
        assert!(!ProtectedBranches::of(&state).matches("main"));
    }

    #[test]
    fn tells_which_pattern_is_not_a_regular_expression() {
        assert_eq!(invalid(&parse("main;release/*")), None);
        let (pattern, error) = invalid(&parse("main;feature/(")).unwrap();
        assert_eq!(pattern, "feature/(");
        assert!(!error.is_empty());
        assert_eq!(join(&parse("a; b")), "a;b");
    }
}
