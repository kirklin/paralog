use std::hash::Hasher as _;

use rustc_hash::{FxHashMap, FxHasher};

use crate::diff::{self, DiffOptions, Hunk, Whitespace};

/// Names a block of changed lines by the lines it removes and adds, so the same block is
/// recognized again after the file changes somewhere else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HunkKey {
    hash: u64,
    /// Which of the blocks with the same lines this is, counting from the top.
    occurrence: u32,
}

/// The key of each hunk of the change from `old` to `new`.
pub fn hunk_keys(old: &str, new: &str, hunks: &[Hunk]) -> Vec<HunkKey> {
    let old_ranges = diff::line_ranges(old);
    let new_ranges = diff::line_ranges(new);
    let mut seen: FxHashMap<u64, u32> = FxHashMap::default();
    hunks
        .iter()
        .map(|hunk| {
            let mut hasher = FxHasher::default();
            for line in hunk.old.clone() {
                hasher.write(old[old_ranges[line as usize].clone()].as_bytes());
                hasher.write_u8(0xff);
            }
            hasher.write_u8(0xfe);
            for line in hunk.new.clone() {
                hasher.write(new[new_ranges[line as usize].clone()].as_bytes());
                hasher.write_u8(0xff);
            }
            let hash = hasher.finish();
            let occurrence = seen.entry(hash).or_default();
            let key = HunkKey {
                hash,
                occurrence: *occurrence,
            };
            *occurrence += 1;
            key
        })
        .collect()
}

/// The options that find the hunks a file can be split into: every byte counts.
pub const EXACT: DiffOptions = DiffOptions {
    whitespace: Whitespace::Exact,
    ignore_blank_lines: false,
    words: false,
};

fn strip_bom(bytes: &[u8]) -> (bool, &[u8]) {
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => (true, rest),
        _ => (false, bytes),
    }
}

/// Whether the change from `old` to `new` can be split into blocks, as [`PartialText::new`]
/// decides, without comparing the two.
pub fn splittable(old: &[u8], new: &[u8]) -> bool {
    if diff::is_binary(old) || diff::is_binary(new) {
        return false;
    }
    let (old_bom, old) = strip_bom(old);
    let (new_bom, new) = strip_bom(new);
    (old_bom == new_bom || old.is_empty())
        && std::str::from_utf8(old).is_ok()
        && std::str::from_utf8(new).is_ok()
}

/// A change to a text file split into blocks that can be kept or left out one by one.
pub struct PartialText {
    old: String,
    new: String,
    bom: bool,
    pub hunks: Vec<Hunk>,
    pub keys: Vec<HunkKey>,
}

impl PartialText {
    /// Splits the change from `old` to `new`, or gives `None` when the file can only be taken
    /// whole: binary content, text that isn't UTF-8, or a byte order mark added or removed.
    pub fn new(old: &[u8], new: &[u8]) -> Option<Self> {
        if !splittable(old, new) {
            return None;
        }
        let (_, old) = strip_bom(old);
        let (new_bom, new) = strip_bom(new);
        let old = std::str::from_utf8(old).ok()?.to_owned();
        let new = std::str::from_utf8(new).ok()?.to_owned();
        let hunks = diff::diff(&old, &new, EXACT);
        let keys = hunk_keys(&old, &new, &hunks);
        Some(Self {
            old,
            new,
            bom: new_bom,
            hunks,
            keys,
        })
    }

    /// The file with the hunks in `chosen` applied to its old version and the rest left out.
    pub fn apply(&self, chosen: &[bool]) -> Vec<u8> {
        let text = diff::apply_hunks(&self.old, &self.new, &self.hunks, chosen);
        let mut bytes = if self.bom {
            vec![0xEF, 0xBB, 0xBF]
        } else {
            Vec::new()
        };
        bytes.extend_from_slice(text.as_bytes());
        bytes
    }

    /// The file with the hunks whose keys are in `left_out` left out.
    pub fn apply_except(&self, left_out: &[HunkKey]) -> Vec<u8> {
        let chosen: Vec<bool> = self
            .keys
            .iter()
            .map(|key| !left_out.contains(key))
            .collect();
        self.apply(&chosen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_line_breaks_and_the_byte_order_mark() {
        let old = b"\xEF\xBB\xBFone\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\nseven\r\neight\r\n";
        let new = b"\xEF\xBB\xBFONE\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\nseven\r\nEIGHT\r\n";
        let partial = PartialText::new(old, new).unwrap();
        assert_eq!(partial.hunks.len(), 2);
        assert_eq!(
            partial.apply(&[false, true]),
            b"\xEF\xBB\xBFone\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\nseven\r\nEIGHT\r\n"
        );
        assert_eq!(partial.apply(&[true, true]), new);
        assert_eq!(partial.apply(&[false, false]), old);
    }

    #[test]
    fn a_last_line_without_a_break_gets_one_in_the_file_style() {
        let partial = PartialText::new(b"a\r\nb", b"a\r\nb\r\nc\r\n").unwrap();
        assert_eq!(partial.apply(&[true]), b"a\r\nb\r\nc\r\n");
    }

    #[test]
    fn keys_survive_changes_elsewhere_and_tell_equal_blocks_apart() {
        let old = "x\n1\n2\n3\n4\n5\nx\n6\n7\n8\n9\n";
        let first = "y\n1\n2\n3\n4\n5\ny\n6\n7\n8\n9\n";
        let second = "y\n1\n2\n3\n4\n5\ny\n6\n7\n8\nnine\n";
        let before = PartialText::new(old.as_bytes(), first.as_bytes()).unwrap();
        let after = PartialText::new(old.as_bytes(), second.as_bytes()).unwrap();
        assert_eq!(before.keys.len(), 2);
        assert_ne!(before.keys[0], before.keys[1]);
        assert_eq!(after.keys.len(), 3);
        assert_eq!(&after.keys[..2], &before.keys[..]);
        assert_eq!(
            after.apply_except(&[before.keys[1]]),
            b"y\n1\n2\n3\n4\n5\nx\n6\n7\n8\nnine\n"
        );
    }

    #[test]
    fn files_that_are_not_utf8_text_are_taken_whole() {
        assert!(PartialText::new(b"caf\xe9\n", b"caf\xe9!\n").is_none());
        assert!(PartialText::new(b"a\0b", b"a\0c").is_none());
        assert!(PartialText::new(b"\xEF\xBB\xBFa\n", b"a\n").is_none());
        assert!(PartialText::new(b"", b"\xEF\xBB\xBFa\n").is_some());
    }
}
