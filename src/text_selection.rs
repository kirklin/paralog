use std::borrow::Cow;
use std::ops::Range;

/// A place in rows of text: a row and a byte of its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub row: u32,
    pub offset: usize,
}

impl Place {
    pub fn new(row: u32, offset: usize) -> Self {
        Self { row, offset }
    }
}

/// Text selected from `anchor`, where the mouse went down, to `head`, where it is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextSelection {
    pub anchor: Place,
    pub head: Place,
}

impl TextSelection {
    /// Nothing selected yet, at `place`.
    pub fn at(place: Place) -> Self {
        Self {
            anchor: place,
            head: place,
        }
    }

    pub fn new(anchor: Place, head: Place) -> Self {
        Self { anchor, head }
    }

    pub fn start(&self) -> Place {
        self.anchor.min(self.head)
    }

    pub fn end(&self) -> Place {
        self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// The bytes of row `row`, whose text is `len` bytes long, that the selection covers.
    pub fn covers(&self, row: u32, len: usize) -> Option<Range<usize>> {
        let (start, end) = (self.start(), self.end());
        if row < start.row || row > end.row {
            return None;
        }
        let from = if row == start.row {
            start.offset.min(len)
        } else {
            0
        };
        let to = if row == end.row {
            end.offset.min(len)
        } else {
            len
        };
        Some(from..to.max(from))
    }

    /// Whether the line break after row `row` is selected.
    pub fn covers_break(&self, row: u32) -> bool {
        row >= self.start().row && row < self.end().row
    }

    /// The text the selection covers, with `text` giving the text of each row; rows are
    /// joined by line breaks.
    pub fn text<'a>(&self, mut text: impl FnMut(u32) -> Cow<'a, str>) -> String {
        let (start, end) = (self.start(), self.end());
        let mut selected = String::new();
        for row in start.row..=end.row {
            let line = text(row);
            if let Some(range) = self.covers(row, line.len()) {
                selected.push_str(&line[range]);
            }
            if row < end.row {
                selected.push('\n');
            }
        }
        selected
    }
}

/// The word around byte `offset` of `text`: a run of letters, digits and underscores, of
/// spaces, or of other characters, as the character at `offset` is.
pub fn word_at(text: &str, offset: usize) -> Range<usize> {
    #[derive(PartialEq)]
    enum Kind {
        Word,
        Space,
        Other,
    }
    let kind = |character: char| {
        if character.is_alphanumeric() || character == '_' {
            Kind::Word
        } else if character.is_whitespace() {
            Kind::Space
        } else {
            Kind::Other
        }
    };
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let Some(character) = text[offset..]
        .chars()
        .next()
        .or_else(|| text[..offset].chars().next_back())
    else {
        return offset..offset;
    };
    let wanted = kind(character);
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, character)| kind(*character) == wanted)
        .last()
        .map_or(offset, |(index, _)| index);
    let end = text[offset..]
        .char_indices()
        .find(|(_, character)| kind(*character) != wanted)
        .map_or(text.len(), |(index, _)| offset + index);
    start..end.max(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(row: u32) -> Cow<'static, str> {
        ["fn main() {", "    run();", "}"][row as usize].into()
    }

    #[test]
    fn copies_across_rows_from_either_end() {
        let forward = TextSelection::new(Place::new(0, 3), Place::new(1, 7));
        assert_eq!(forward.text(rows), "main() {\n    run");
        let backward = TextSelection::new(Place::new(1, 7), Place::new(0, 3));
        assert_eq!(backward.text(rows), "main() {\n    run");
        let whole = TextSelection::new(Place::new(0, 0), Place::new(2, 1));
        assert_eq!(whole.text(rows), "fn main() {\n    run();\n}");
        let lines = TextSelection::new(Place::new(1, 0), Place::new(2, 0));
        assert_eq!(lines.text(rows), "    run();\n", "the line and its break");
    }

    #[test]
    fn tells_what_each_row_has_selected() {
        let selection = TextSelection::new(Place::new(2, 1), Place::new(0, 3));
        assert_eq!(selection.covers(0, 11), Some(3..11));
        assert_eq!(selection.covers(1, 10), Some(0..10));
        assert_eq!(selection.covers(2, 1), Some(0..1));
        assert_eq!(selection.covers(3, 4), None);
        assert!(selection.covers_break(0));
        assert!(selection.covers_break(1));
        assert!(!selection.covers_break(2));
    }

    #[test]
    fn finds_words_spaces_and_signs() {
        let text = "let total_price = price * 2;";
        assert_eq!(&text[word_at(text, 6)], "total_price");
        assert_eq!(&text[word_at(text, 4)], "total_price");
        assert_eq!(&text[word_at(text, 3)], " ");
        assert_eq!(&text[word_at(text, 16)], "=");
        assert_eq!(&text[word_at(text, text.len())], ";");
        assert_eq!(&"提交 记录"[word_at("提交 记录", 3)], "提交");
        assert_eq!(word_at("", 0), 0..0);
    }
}
