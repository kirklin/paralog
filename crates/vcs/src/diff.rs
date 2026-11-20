use std::hash::Hash;
use std::ops::Range;

use imara_diff::{Algorithm, Diff, InternedInput, TokenSource};

/// How whitespace counts when comparing lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Whitespace {
    #[default]
    Exact,
    /// Spaces at the start and end of lines don't count.
    Trim,
    /// No whitespace counts.
    Ignore,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DiffOptions {
    pub whitespace: Whitespace,
    /// Changes that only add or remove empty lines don't count.
    pub ignore_blank_lines: bool,
    /// Also find the changed words inside changed lines.
    pub words: bool,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            whitespace: Whitespace::Exact,
            ignore_blank_lines: false,
            words: true,
        }
    }
}

/// A block of lines that differs: `old` lines were replaced by `new` lines. Line numbers
/// start at 0. Inside, `old_words` and `new_words` mark the changed bytes of each line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old: Range<u32>,
    pub new: Range<u32>,
    pub old_words: Vec<(u32, Range<u32>)>,
    pub new_words: Vec<(u32, Range<u32>)>,
}

impl Hunk {
    pub fn is_insertion(&self) -> bool {
        self.old.is_empty()
    }

    pub fn is_deletion(&self) -> bool {
        self.new.is_empty()
    }
}

/// Splits `text` into lines the way Git counts them: at `\n`, dropping a `\r` before it,
/// with no extra line after a final line break.
pub fn line_ranges(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut ranges = Vec::new();
    let mut start = 0;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'\n' {
            let end = if index > start && bytes[index - 1] == b'\r' {
                index - 1
            } else {
                index
            };
            ranges.push(start..end);
            start = index + 1;
        }
    }
    if start < text.len() {
        ranges.push(start..text.len());
    }
    ranges
}

/// Whether `bytes` look like a binary file: Git's test, a zero byte near the start.
pub fn is_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(8000)].contains(&0)
}

/// Text of a file's bytes: UTF-8, or UTF-16 when it starts with a byte order mark.
pub fn decode(bytes: &[u8]) -> String {
    match bytes {
        [0xFF, 0xFE, rest @ ..] => String::from_utf16_lossy(
            &rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect::<Vec<_>>(),
        ),
        [0xFE, 0xFF, rest @ ..] => String::from_utf16_lossy(
            &rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_be_bytes(*pair))
                .collect::<Vec<_>>(),
        ),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

struct Tokens<T>(Vec<T>);

impl<T: Hash + Eq + Clone> TokenSource for Tokens<T> {
    type Token = T;
    type Tokenizer = std::vec::IntoIter<T>;

    fn tokenize(&self) -> Self::Tokenizer {
        self.0.clone().into_iter()
    }

    fn estimate_tokens(&self) -> u32 {
        self.0.len() as u32
    }
}

fn normalize(line: &str, whitespace: Whitespace) -> String {
    match whitespace {
        Whitespace::Exact => line.to_owned(),
        Whitespace::Trim => line.trim().to_owned(),
        Whitespace::Ignore => line
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect(),
    }
}

/// The blocks of lines that differ between `old` and `new`.
pub fn diff(old: &str, new: &str, options: DiffOptions) -> Vec<Hunk> {
    let old_ranges = line_ranges(old);
    let new_ranges = line_ranges(new);
    let old_lines: Vec<String> = old_ranges
        .iter()
        .map(|range| normalize(&old[range.clone()], options.whitespace))
        .collect();
    let new_lines: Vec<String> = new_ranges
        .iter()
        .map(|range| normalize(&new[range.clone()], options.whitespace))
        .collect();
    let input = InternedInput::new(Tokens(old_lines.clone()), Tokens(new_lines.clone()));
    let mut result = Diff::compute(Algorithm::Histogram, &input);
    result.postprocess_no_heuristic(&input);
    let mut hunks: Vec<Hunk> = result
        .hunks()
        .map(|hunk| Hunk {
            old: hunk.before,
            new: hunk.after,
            old_words: Vec::new(),
            new_words: Vec::new(),
        })
        .collect();
    if options.ignore_blank_lines {
        hunks.retain(|hunk| {
            let blank = |lines: &[String], range: &Range<u32>| {
                lines[range.start as usize..range.end as usize]
                    .iter()
                    .all(|line| line.trim().is_empty())
            };
            !(blank(&old_lines, &hunk.old) && blank(&new_lines, &hunk.new))
        });
    }
    if options.words {
        for hunk in &mut hunks {
            if hunk.old.is_empty() || hunk.new.is_empty() || hunk.old.len() + hunk.new.len() > 400 {
                continue;
            }
            let old_side: Vec<(u32, &str)> = hunk
                .old
                .clone()
                .map(|line| (line, &old[old_ranges[line as usize].clone()]))
                .collect();
            let new_side: Vec<(u32, &str)> = hunk
                .new
                .clone()
                .map(|line| (line, &new[new_ranges[line as usize].clone()]))
                .collect();
            let (old_words, new_words) = changed_words(&old_side, &new_side, options.whitespace);
            hunk.old_words = old_words;
            hunk.new_words = new_words;
        }
    }
    hunks
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Word,
    Space,
    Other,
}

fn class(character: char) -> Class {
    if character.is_alphanumeric() && character.is_ascii() || character == '_' {
        Class::Word
    } else if character.is_whitespace() {
        Class::Space
    } else {
        Class::Other
    }
}

/// The words of `lines`: runs of letters and digits, runs of spaces, and each other
/// character on its own, so that every Chinese character is a word. Lines are separated by
/// a line break token.
fn words<'a>(lines: &[(u32, &'a str)]) -> Vec<(u32, Range<u32>, &'a str)> {
    let mut tokens = Vec::new();
    for (position, (line, text)) in lines.iter().enumerate() {
        if position > 0 {
            tokens.push((u32::MAX, 0..0, "\n"));
        }
        let mut start: Option<(usize, Class)> = None;
        for (offset, character) in text.char_indices() {
            let kind = class(character);
            if let Some((begin, current)) = start {
                if current == kind && kind != Class::Other {
                    continue;
                }
                tokens.push((*line, begin as u32..offset as u32, &text[begin..offset]));
            }
            start = Some((offset, kind));
        }
        if let Some((begin, _)) = start {
            tokens.push((*line, begin as u32..text.len() as u32, &text[begin..]));
        }
    }
    tokens
}

type LineRanges = Vec<(u32, Range<u32>)>;

fn changed_words(
    old: &[(u32, &str)],
    new: &[(u32, &str)],
    whitespace: Whitespace,
) -> (LineRanges, LineRanges) {
    let old_tokens = words(old);
    let new_tokens = words(new);
    let key = |text: &str| -> String {
        if whitespace != Whitespace::Exact && text.chars().all(char::is_whitespace) && text != "\n"
        {
            " ".to_owned()
        } else {
            text.to_owned()
        }
    };
    let input = InternedInput::new(
        Tokens(
            old_tokens
                .iter()
                .map(|(_, _, text)| key(text))
                .collect::<Vec<_>>(),
        ),
        Tokens(
            new_tokens
                .iter()
                .map(|(_, _, text)| key(text))
                .collect::<Vec<_>>(),
        ),
    );
    let result = Diff::compute(Algorithm::Histogram, &input);
    let collect = |tokens: &[(u32, Range<u32>, &str)], changed: &dyn Fn(u32) -> bool| {
        let mut ranges: LineRanges = Vec::new();
        for (index, (line, range, text)) in tokens.iter().enumerate() {
            if !changed(index as u32) || *line == u32::MAX {
                continue;
            }
            if whitespace != Whitespace::Exact && text.chars().all(char::is_whitespace) {
                continue;
            }
            match ranges.last_mut() {
                Some((last_line, last)) if *last_line == *line && last.end == range.start => {
                    last.end = range.end
                }
                _ => ranges.push((*line, range.clone())),
            }
        }
        ranges
    };
    let old_words = collect(&old_tokens, &|index| result.is_removed(index));
    let new_words = collect(&new_tokens, &|index| result.is_added(index));
    (old_words, new_words)
}

/// The text of `old` with the hunks in `chosen` applied from `new`: how a file looks when only
/// some of its changes are kept.
pub fn apply_hunks(old: &str, new: &str, hunks: &[Hunk], chosen: &[bool]) -> String {
    let old_ranges = line_ranges(old);
    let new_ranges = line_ranges(new);
    let line_with_break = |text: &str, ranges: &[Range<usize>], line: usize| -> String {
        let end = if line + 1 < ranges.len() {
            ranges[line + 1].start
        } else {
            text.len()
        };
        text[ranges[line].start..end].to_owned()
    };
    // A line that ended the file gets a break when more lines follow it, in the file's style.
    let line_break = if new.contains("\r\n") || (!new.contains('\n') && old.contains("\r\n")) {
        "\r\n"
    } else {
        "\n"
    };
    let mut out = String::with_capacity(old.len().max(new.len()));
    let mut old_line = 0usize;
    for (hunk, take) in hunks.iter().zip(chosen) {
        while old_line < hunk.old.start as usize {
            out.push_str(&line_with_break(old, &old_ranges, old_line));
            old_line += 1;
        }
        if *take {
            for line in hunk.new.clone() {
                let text = line_with_break(new, &new_ranges, line as usize);
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push_str(line_break);
                }
                out.push_str(&text);
            }
        } else {
            for line in hunk.old.clone() {
                out.push_str(&line_with_break(old, &old_ranges, line as usize));
            }
        }
        old_line = hunk.old.end as usize;
    }
    while old_line < old_ranges.len() {
        let text = line_with_break(old, &old_ranges, old_line);
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(line_break);
        }
        out.push_str(&text);
        old_line += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranges(hunks: &[Hunk]) -> Vec<(Range<u32>, Range<u32>)> {
        hunks
            .iter()
            .map(|hunk| (hunk.old.clone(), hunk.new.clone()))
            .collect()
    }

    #[test]
    fn finds_changed_inserted_and_deleted_lines() {
        let old = "a\nb\nc\nd\ne\n";
        let new = "a\nB\nc\ne\nf\n";
        let hunks = diff(old, new, DiffOptions::default());
        assert_eq!(
            ranges(&hunks),
            vec![(1..2, 1..2), (3..4, 3..3), (5..5, 4..5)]
        );
        assert!(hunks[1].is_deletion());
        assert!(hunks[2].is_insertion());
    }

    #[test]
    fn marks_the_changed_words_of_changed_lines() {
        let old = "let total = price * count;\n";
        let new = "let total = price * amount + tax;\n";
        let hunks = diff(old, new, DiffOptions::default());
        assert_eq!(hunks.len(), 1);
        let old_text: Vec<&str> = hunks[0]
            .old_words
            .iter()
            .map(|(_, range)| &old[range.start as usize..range.end as usize])
            .collect();
        let new_text: Vec<&str> = hunks[0]
            .new_words
            .iter()
            .map(|(_, range)| &new[range.start as usize..range.end as usize])
            .collect();
        assert_eq!(old_text, ["count"]);
        assert_eq!(new_text, ["amount + tax"]);
    }

    #[test]
    fn every_chinese_character_is_its_own_word() {
        let hunks = diff("修复登录页\n", "修复注册页\n", DiffOptions::default());
        let changed = &hunks[0].new_words;
        assert_eq!(changed.len(), 1);
        assert_eq!(
            &"修复注册页"[changed[0].1.start as usize..changed[0].1.end as usize],
            "注册"
        );
    }

    #[test]
    fn whitespace_options_hide_spacing_changes() {
        let old = "fn main() {\n  run();\n}\n";
        let new = "fn main() {\n    run();\n}\n";
        assert_eq!(diff(old, new, DiffOptions::default()).len(), 1);
        let trimmed = DiffOptions {
            whitespace: Whitespace::Trim,
            ..DiffOptions::default()
        };
        assert!(diff(old, new, trimmed).is_empty());
        let ignored = DiffOptions {
            whitespace: Whitespace::Ignore,
            ..DiffOptions::default()
        };
        assert!(diff("a = 1\n", "a=1\n", ignored).is_empty());
        let blank = DiffOptions {
            ignore_blank_lines: true,
            ..DiffOptions::default()
        };
        assert!(diff("a\nb\n", "a\n\nb\n", blank).is_empty());
    }

    #[test]
    fn applies_only_the_chosen_hunks() {
        let old = "one\ntwo\nthree\nfour\n";
        let new = "one\nTWO\nthree\nfour\nfive\n";
        let hunks = diff(old, new, DiffOptions::default());
        assert_eq!(hunks.len(), 2);
        assert_eq!(
            apply_hunks(old, new, &hunks, &[true, false]),
            "one\nTWO\nthree\nfour\n"
        );
        assert_eq!(
            apply_hunks(old, new, &hunks, &[false, true]),
            "one\ntwo\nthree\nfour\nfive\n"
        );
        assert_eq!(apply_hunks(old, new, &hunks, &[true, true]), new);
        assert_eq!(apply_hunks(old, new, &hunks, &[false, false]), old);
        // A file without a final line break keeps that.
        let hunks = diff("a\nb", "a\nB", DiffOptions::default());
        assert_eq!(apply_hunks("a\nb", "a\nB", &hunks, &[true]), "a\nB");
    }

    #[test]
    fn detects_binary_and_decodes_text() {
        assert!(is_binary(b"PNG\0\x01"));
        assert!(!is_binary("中文".as_bytes()));
        assert_eq!(decode(&[0xEF, 0xBB, 0xBF, b'h', b'i']), "hi");
        assert_eq!(decode(&[0xFF, 0xFE, b'h', 0, b'i', 0]), "hi");
    }
}
