use std::ops::Range;
use std::time::Duration;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, DispatchPhase, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, Font, Hitbox, HitboxBehavior, Hsla,
    IntoElement, KeyBinding, KeyContext, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Render, ScrollHandle, ShapedLine, SharedString, Task, TextAlign, UTF16Selection,
    Window, actions, canvas, div, fill, point, prelude::*, px, size,
};
use syntax::{Language, Span};
use ui::{
    ActiveTheme, Backspace, Copy, Cut, Delete, DeleteToLineStart, DeleteWordLeft, DeleteWordRight,
    Enter, MoveDown, MoveLeft, MoveRight, MoveToEnd, MoveToLineEnd, MoveToLineStart, MoveToStart,
    MoveUp, MoveWordLeft, MoveWordRight, Paste, Redo, SelectAll, SelectDown, SelectLeft,
    SelectRight, SelectToEnd, SelectToLineEnd, SelectToLineStart, SelectToStart, SelectUp,
    SelectWordLeft, SelectWordRight, Theme, Undo, offset_from_utf16, offset_to_utf16,
};
use unicode_segmentation::UnicodeSegmentation as _;

use crate::diff::paint::{Expanded, columns, expand_tabs, styled_runs};

const BLINK_INTERVAL: Duration = Duration::from_millis(500);
const MAX_UNDO: usize = 200;
const TEXT_PADDING: Pixels = px(8.);
/// Room on either side of a note.
const NOTE_PADDING: Pixels = px(10.);
/// Lines left to scroll past the end, so the last line need not sit at the bottom edge.
const OVERSCROLL_LINES: f32 = 3.;

actions!(code_editor, [Indent, Outdent]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", Indent, Some("CodeEditor")),
        KeyBinding::new("shift-tab", Outdent, Some("CodeEditor")),
    ]);
}

/// A background over whole lines, such as the color of a conflict.
#[derive(Clone, Debug, PartialEq)]
pub struct LineMark {
    pub lines: Range<u32>,
    pub background: Hsla,
}

/// A note shown beside lines, such as who last changed them.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub text: SharedString,
    /// How recent what the note tells is, from 0 for the oldest to 1 for the newest; newer
    /// notes sit on a stronger tint of the brand color.
    pub heat: f32,
}

/// Notes in a column left of the line numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notes {
    pub notes: Vec<Note>,
    /// For each line, the note beside it, as an index into `notes`.
    pub lines: Vec<Option<u32>>,
}

impl Notes {
    fn of_line(&self, line: usize) -> Option<&Note> {
        let note = (*self.lines.get(line)?)?;
        self.notes.get(note as usize)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum CodeEditorEvent {
    /// Bytes `old` of the text became the `new_len` bytes now at `old.start`.
    Edited { old: Range<usize>, new_len: usize },
    /// The pointer moved onto the note beside line `line`, or off the notes.
    NoteHovered {
        line: Option<usize>,
        position: Point<Pixels>,
    },
    /// The note beside line `line` was clicked.
    NoteClicked {
        line: usize,
        position: Point<Pixels>,
        button: MouseButton,
    },
}

#[derive(Clone)]
struct Snapshot {
    text: String,
    selection: Range<usize>,
}

/// Where the editor was drawn last frame, for the mouse and input methods.
#[derive(Clone, Copy)]
struct Frame {
    bounds: Bounds<Pixels>,
    /// Where column zero of the text sits, before scrolling.
    text_left: Pixels,
    scroll: Point<Pixels>,
    line_height: Pixels,
}

/// An editor of source code: line numbers, colors by language, selection, undo, and input
/// methods. Draws only the lines on screen, so long files stay quick.
pub struct CodeEditor {
    text: String,
    /// The byte where each line starts; the text always has at least one line.
    line_starts: Vec<usize>,
    language: Option<Language>,
    spans: Vec<Vec<Span>>,
    /// The most columns any line takes once tabs are expanded.
    widest: usize,
    /// Text beside this one that scrolls sideways with it: where its lines start across, and
    /// the most columns any of them takes.
    beside: Option<(Pixels, usize)>,
    selection: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    /// The x the caret keeps while moving up and down through shorter lines.
    goal_x: Option<Pixels>,
    undo_stack: Vec<Snapshot>,
    redo_stack: Vec<Snapshot>,
    /// Typing that goes on from the last insertion joins its undo step.
    typing: bool,
    marks: Vec<LineMark>,
    /// Whether the text can only be read, selected and copied.
    read_only: bool,
    notes: Option<Notes>,
    /// How wide the notes column is, once measured.
    notes_width: Option<Pixels>,
    /// The size of code the notes column was measured at.
    notes_font_size: Pixels,
    /// The line whose note the pointer is on.
    hovered_note: Option<usize>,
    scroll: ScrollHandle,
    /// Scroll the caret into view on the next frame.
    autoscroll: bool,
    selecting: bool,
    frame: Option<Frame>,
    cursor_visible: bool,
    blink_epoch: usize,
    _blink: Option<Task<()>>,
    focus_handle: FocusHandle,
}

impl EventEmitter<CodeEditorEvent> for CodeEditor {}

impl Focusable for CodeEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(
        text.bytes()
            .enumerate()
            .filter(|(_, byte)| *byte == b'\n')
            .map(|(index, _)| index + 1),
    );
    starts
}

impl CodeEditor {
    pub fn new(
        text: impl Into<String>,
        language: Option<Language>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut editor = Self {
            text: String::new(),
            line_starts: vec![0],
            language,
            spans: Vec::new(),
            widest: 0,
            beside: None,
            selection: 0..0,
            reversed: false,
            marked: None,
            goal_x: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            typing: false,
            marks: Vec::new(),
            read_only: false,
            notes: None,
            notes_width: None,
            notes_font_size: px(0.),
            hovered_note: None,
            scroll: ScrollHandle::new(),
            autoscroll: false,
            selecting: false,
            frame: None,
            cursor_visible: true,
            blink_epoch: 0,
            _blink: None,
            focus_handle: cx.focus_handle(),
        };
        editor.text = text.into();
        editor.reindex();
        editor
    }

    /// Makes the text one to read, select and copy only.
    pub fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    /// Shows `notes` left of the line numbers, replacing the notes given before.
    pub fn set_notes(&mut self, notes: Notes, cx: &mut Context<Self>) {
        self.notes = Some(notes);
        self.notes_width = None;
        self.hovered_note = None;
        cx.notify();
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// The byte where line `line` starts; past the last line, the end of the text.
    pub fn line_start(&self, line: usize) -> usize {
        self.line_starts
            .get(line)
            .copied()
            .unwrap_or(self.text.len())
    }

    /// The line byte `offset` is on.
    pub fn line_of(&self, offset: usize) -> usize {
        self.line_starts.partition_point(|start| *start <= offset) - 1
    }

    /// The bytes of line `line`, without its line break.
    pub fn line_range(&self, line: usize) -> Range<usize> {
        let start = self.line_starts[line];
        let mut end = self
            .line_starts
            .get(line + 1)
            .map_or(self.text.len(), |next| next - 1);
        if end > start && self.text.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        start..end
    }

    pub fn scroll_handle(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// Lets the text scroll sideways as far as text shown beside it in the same width needs,
    /// whose lines start `left` across and take up to `columns` columns.
    pub fn scroll_with(&mut self, left: Pixels, columns: usize, cx: &mut Context<Self>) {
        self.beside = Some((left, columns));
        cx.notify();
    }

    /// Colors whole lines, replacing the marks given before.
    pub fn set_marks(&mut self, marks: Vec<LineMark>, cx: &mut Context<Self>) {
        self.marks = marks;
        cx.notify();
    }

    /// Scrolls so that line `line` sits in the middle of the editor.
    pub fn reveal_line(&mut self, line: usize, cx: &mut Context<Self>) {
        let height = self.scroll.bounds().size.height;
        let line_height = cx.theme().code_line_height;
        let top = (line_height * line as f32 - height / 2. + line_height).max(px(0.));
        let offset = self.scroll.offset();
        self.scroll.set_offset(point(offset.x, -top));
        cx.notify();
    }

    /// Puts the caret at byte `offset`.
    pub fn move_caret(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.move_to(offset.min(self.text.len()), cx);
    }

    /// Replaces bytes `range` with `text` as one step the user can undo.
    pub fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        self.typing = false;
        self.edit(range, text, cx);
        self.typing = false;
    }

    fn reindex(&mut self) {
        self.line_starts = line_starts(&self.text);
        self.spans = match self.language {
            Some(language) => syntax::highlight_lines(language, &self.text),
            None => Vec::new(),
        };
        self.widest = (0..self.line_starts.len())
            .map(|line| columns(&self.text[self.line_range(line)]))
            .max()
            .unwrap_or(0);
    }

    fn cursor(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    fn anchor(&self) -> usize {
        if self.reversed {
            self.selection.end
        } else {
            self.selection.start
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selection = offset..offset;
        self.reversed = false;
        self.after_caret_moved(cx);
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let anchor = self.anchor();
        if offset < anchor {
            self.selection = offset..anchor;
            self.reversed = true;
        } else {
            self.selection = anchor..offset;
            self.reversed = false;
        }
        self.after_caret_moved(cx);
    }

    fn after_caret_moved(&mut self, cx: &mut Context<Self>) {
        self.typing = false;
        self.autoscroll = true;
        self.restart_blink(cx);
        cx.notify();
    }

    fn restart_blink(&mut self, cx: &mut Context<Self>) {
        self.cursor_visible = true;
        self.blink_epoch += 1;
        let epoch = self.blink_epoch;
        self._blink = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK_INTERVAL).await;
                let alive = this.update(cx, |this, cx| {
                    if this.blink_epoch != epoch {
                        return false;
                    }
                    this.cursor_visible = !this.cursor_visible;
                    cx.notify();
                    true
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.text[..offset]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.text[offset..]
            .grapheme_indices(true)
            .nth(1)
            .map_or(self.text.len(), |(index, _)| offset + index)
    }

    fn previous_word_start(&self, offset: usize) -> usize {
        self.text[..offset]
            .unicode_word_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next_word_end(&self, offset: usize) -> usize {
        self.text[offset..]
            .unicode_word_indices()
            .next()
            .map_or(self.text.len(), |(index, word)| offset + index + word.len())
    }

    fn word_range(&self, offset: usize) -> Range<usize> {
        let line = self.line_range(self.line_of(offset));
        self.text[line.clone()]
            .split_word_bound_indices()
            .map(|(index, word)| line.start + index..line.start + index + word.len())
            .find(|range| range.start <= offset && offset < range.end)
            .unwrap_or(offset..offset)
    }

    /// The text of line `line` as drawn, and the runs that color it.
    fn shaped(
        &self,
        line: usize,
        font: &Font,
        theme: &Theme,
        window: &Window,
    ) -> (ShapedLine, Expanded) {
        let text = &self.text[self.line_range(line)];
        let expanded = expand_tabs(text);
        let spans = self.spans.get(line).map(Vec::as_slice).unwrap_or(&[]);
        let runs = styled_runs(
            &expanded,
            spans,
            &[],
            font,
            theme,
            gpui::transparent_black(),
        );
        let shaped = window.text_system().shape_line(
            expanded.display.clone().into(),
            theme.code_font_size,
            &runs,
            None,
        );
        (shaped, expanded)
    }

    /// How far from the text's left edge byte `offset` sits.
    fn x_of(&self, offset: usize, window: &Window, cx: &App) -> Pixels {
        let theme = cx.theme().clone();
        let font = gpui::font(theme.mono_font.clone());
        let line = self.line_of(offset);
        let (shaped, expanded) = self.shaped(line, &font, &theme, window);
        let column = offset - self.line_range(line).start;
        shaped.x_for_index(expanded.to_display(column))
    }

    /// The byte of line `line` nearest to `x` from the text's left edge.
    fn offset_at_x(&self, line: usize, x: Pixels, window: &Window, cx: &App) -> usize {
        let theme = cx.theme().clone();
        let font = gpui::font(theme.mono_font.clone());
        let (shaped, expanded) = self.shaped(line, &font, &theme, window);
        let display = shaped.closest_index_for_x(x.max(px(0.)));
        self.line_range(line).start + expanded.to_source(display)
    }

    /// The byte under `position`, a point in the window.
    fn offset_for_point(&self, position: Point<Pixels>, window: &Window, cx: &App) -> usize {
        let Some(frame) = self.frame else {
            return 0;
        };
        let y = position.y - frame.bounds.origin.y - frame.scroll.y;
        let line = ((y / frame.line_height).floor().max(0.) as usize).min(self.line_count() - 1);
        let x = position.x - frame.text_left - frame.scroll.x;
        self.offset_at_x(line, x, window, cx)
    }

    /// Replaces bytes `range` with `new_text`, keeping a step to undo and telling who listens.
    fn edit(&mut self, range: Range<usize>, new_text: &str, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if !self.typing {
            self.push_undo();
        }
        self.redo_stack.clear();
        self.text.replace_range(range.clone(), new_text);
        let end = range.start + new_text.len();
        self.selection = end..end;
        self.reversed = false;
        self.marked = None;
        self.goal_x = None;
        self.reindex();
        self.autoscroll = true;
        self.restart_blink(cx);
        cx.emit(CodeEditorEvent::Edited {
            old: range,
            new_len: new_text.len(),
        });
        cx.notify();
    }

    fn push_undo(&mut self) {
        self.undo_stack.push(Snapshot {
            text: self.text.clone(),
            selection: self.selection.clone(),
        });
        if self.undo_stack.len() > MAX_UNDO {
            self.undo_stack.remove(0);
        }
    }

    /// Puts back `snapshot`, telling who listens about the bytes that changed.
    fn restore(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        let old = std::mem::replace(&mut self.text, snapshot.text);
        let prefix = old
            .bytes()
            .zip(self.text.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = old.as_bytes()[prefix..]
            .iter()
            .rev()
            .zip(self.text.as_bytes()[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        self.selection = snapshot.selection;
        self.reversed = false;
        self.marked = None;
        self.typing = false;
        self.reindex();
        self.autoscroll = true;
        cx.emit(CodeEditorEvent::Edited {
            old: prefix..old.len() - suffix,
            new_len: self.text.len() - suffix - prefix,
        });
        cx.notify();
    }

    fn insert(&mut self, text: &str, cx: &mut Context<Self>) {
        let range = self.marked.clone().unwrap_or(self.selection.clone());
        let joins = self.typing && range.is_empty() && !text.contains('\n');
        self.typing = joins;
        self.edit(range, text, cx);
        self.typing = !text.contains('\n');
    }

    fn delete_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            let cursor = self.cursor();
            let range = offset.min(cursor)..offset.max(cursor);
            if range.is_empty() {
                return;
            }
            self.typing = false;
            self.edit(range, "", cx);
        } else {
            self.typing = false;
            self.edit(self.selection.clone(), "", cx);
        }
    }

    /// The indentation one step adds: a tab when the text indents with tabs.
    fn indent_unit(&self) -> &'static str {
        let uses_tabs = (0..self.line_count().min(2000))
            .any(|line| self.text[self.line_range(line)].starts_with('\t'));
        if uses_tabs { "\t" } else { "    " }
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        let target = self.previous_boundary(self.cursor());
        self.delete_to(target, cx);
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        let target = self.next_boundary(self.cursor());
        self.delete_to(target, cx);
    }

    fn delete_word_left(&mut self, _: &DeleteWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let target = self.previous_word_start(self.cursor());
        self.delete_to(target, cx);
    }

    fn delete_word_right(&mut self, _: &DeleteWordRight, _: &mut Window, cx: &mut Context<Self>) {
        let target = self.next_word_end(self.cursor());
        self.delete_to(target, cx);
    }

    fn delete_to_line_start(
        &mut self,
        _: &DeleteToLineStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.line_starts[self.line_of(self.cursor())];
        self.delete_to(target, cx);
    }

    fn move_left(&mut self, _: &MoveLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        if self.selection.is_empty() {
            let target = self.previous_boundary(self.cursor());
            self.move_to(target, cx);
        } else {
            self.move_to(self.selection.start, cx);
        }
    }

    fn move_right(&mut self, _: &MoveRight, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        if self.selection.is_empty() {
            let target = self.next_boundary(self.cursor());
            self.move_to(target, cx);
        } else {
            self.move_to(self.selection.end, cx);
        }
    }

    /// The byte one line above (`direction` below zero) or below the caret, at the x the caret
    /// keeps.
    fn vertical_target(&mut self, direction: isize, window: &Window, cx: &App) -> usize {
        let cursor = self.cursor();
        let line = self.line_of(cursor);
        let goal = match self.goal_x {
            Some(goal) => goal,
            None => {
                let x = self.x_of(cursor, window, cx);
                self.goal_x = Some(x);
                x
            }
        };
        let target = line as isize + direction;
        if target < 0 {
            return 0;
        }
        if target as usize >= self.line_count() {
            return self.text.len();
        }
        self.offset_at_x(target as usize, goal, window, cx)
    }

    fn move_up(&mut self, _: &MoveUp, window: &mut Window, cx: &mut Context<Self>) {
        let goal = self.goal_x;
        let target = self.vertical_target(-1, window, cx);
        let kept = self.goal_x.or(goal);
        self.move_to(target, cx);
        self.goal_x = kept;
    }

    fn move_down(&mut self, _: &MoveDown, window: &mut Window, cx: &mut Context<Self>) {
        let goal = self.goal_x;
        let target = self.vertical_target(1, window, cx);
        let kept = self.goal_x.or(goal);
        self.move_to(target, cx);
        self.goal_x = kept;
    }

    fn move_word_left(&mut self, _: &MoveWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        let target = self.previous_word_start(self.cursor());
        self.move_to(target, cx);
    }

    fn move_word_right(&mut self, _: &MoveWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        let target = self.next_word_end(self.cursor());
        self.move_to(target, cx);
    }

    /// The start of the line's text after its indentation, or the line's start when the caret
    /// is already there.
    fn smart_line_start(&self, offset: usize) -> usize {
        let range = self.line_range(self.line_of(offset));
        let text = &self.text[range.clone()];
        let indented = range.start + (text.len() - text.trim_start().len());
        if offset == indented {
            range.start
        } else {
            indented
        }
    }

    fn move_to_line_start(&mut self, _: &MoveToLineStart, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        let target = self.smart_line_start(self.cursor());
        self.move_to(target, cx);
    }

    fn move_to_line_end(&mut self, _: &MoveToLineEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        let target = self.line_range(self.line_of(self.cursor())).end;
        self.move_to(target, cx);
    }

    fn move_to_start(&mut self, _: &MoveToStart, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.move_to(0, cx);
    }

    fn move_to_end(&mut self, _: &MoveToEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.move_to(self.text.len(), cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        let target = self.previous_boundary(self.cursor());
        self.select_to(target, cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        let target = self.next_boundary(self.cursor());
        self.select_to(target, cx);
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        let goal = self.goal_x;
        let target = self.vertical_target(-1, window, cx);
        let kept = self.goal_x.or(goal);
        self.select_to(target, cx);
        self.goal_x = kept;
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        let goal = self.goal_x;
        let target = self.vertical_target(1, window, cx);
        let kept = self.goal_x.or(goal);
        self.select_to(target, cx);
        self.goal_x = kept;
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let target = self.previous_word_start(self.cursor());
        self.select_to(target, cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        let target = self.next_word_end(self.cursor());
        self.select_to(target, cx);
    }

    fn select_to_line_start(
        &mut self,
        _: &SelectToLineStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.smart_line_start(self.cursor());
        self.select_to(target, cx);
    }

    fn select_to_line_end(&mut self, _: &SelectToLineEnd, _: &mut Window, cx: &mut Context<Self>) {
        let target = self.line_range(self.line_of(self.cursor())).end;
        self.select_to(target, cx);
    }

    fn select_to_start(&mut self, _: &SelectToStart, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, cx);
    }

    fn select_to_end(&mut self, _: &SelectToEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.text.len(), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.selection = 0..self.text.len();
        self.reversed = false;
        self.after_caret_moved(cx);
    }

    /// The selection, or the caret's whole line with its break when nothing is selected.
    fn copied_range(&self) -> Range<usize> {
        if self.selection.is_empty() {
            let line = self.line_of(self.cursor());
            self.line_starts[line]..self.line_start(line + 1)
        } else {
            self.selection.clone()
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let range = self.copied_range();
        cx.write_to_clipboard(ClipboardItem::new_string(self.text[range].to_owned()));
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        let range = self.copied_range();
        cx.write_to_clipboard(ClipboardItem::new_string(
            self.text[range.clone()].to_owned(),
        ));
        self.typing = false;
        self.edit(range, "", cx);
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.typing = false;
            let range = self.selection.clone();
            self.edit(range, &text, cx);
        }
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(snapshot) = self.undo_stack.pop() {
            self.redo_stack.push(Snapshot {
                text: self.text.clone(),
                selection: self.selection.clone(),
            });
            self.restore(snapshot, cx);
        }
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(snapshot) = self.redo_stack.pop() {
            self.undo_stack.push(Snapshot {
                text: self.text.clone(),
                selection: self.selection.clone(),
            });
            self.restore(snapshot, cx);
        }
    }

    /// Breaks the line, starting the new one as indented as the caret's line.
    fn enter(&mut self, _: &Enter, _: &mut Window, cx: &mut Context<Self>) {
        let line = self.line_range(self.line_of(self.cursor()));
        let text = &self.text[line];
        let indentation = &text[..text.len() - text.trim_start().len()];
        let line_break = if self.text.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let inserted = format!("{line_break}{indentation}");
        self.typing = false;
        let range = self.selection.clone();
        self.edit(range, &inserted, cx);
    }

    fn indent(&mut self, _: &Indent, _: &mut Window, cx: &mut Context<Self>) {
        let unit = self.indent_unit();
        if self.selection.is_empty() {
            self.typing = false;
            let range = self.selection.clone();
            self.edit(range, unit, cx);
            return;
        }
        let (first, last) = (
            self.line_of(self.selection.start),
            self.line_of(
                self.selection
                    .end
                    .saturating_sub(1)
                    .max(self.selection.start),
            ),
        );
        let start = self.line_starts[first];
        let end = self.line_range(last).end;
        let indented: Vec<String> = self.text[start..end]
            .split('\n')
            .map(|line| {
                if line.trim().is_empty() {
                    line.to_owned()
                } else {
                    format!("{unit}{line}")
                }
            })
            .collect();
        let replaced = indented.join("\n");
        self.typing = false;
        self.edit(start..end, &replaced, cx);
        self.selection = start..start + replaced.len();
    }

    fn outdent(&mut self, _: &Outdent, _: &mut Window, cx: &mut Context<Self>) {
        let unit = self.indent_unit();
        let (first, last) = (
            self.line_of(self.selection.start),
            self.line_of(
                self.selection
                    .end
                    .saturating_sub(1)
                    .max(self.selection.start),
            ),
        );
        let start = self.line_starts[first];
        let end = self.line_range(last).end;
        let outdented: Vec<String> = self.text[start..end]
            .split('\n')
            .map(|line| {
                let removed = if line.starts_with('\t') {
                    1
                } else {
                    line.len() - line.trim_start_matches(' ').len()
                };
                line[removed.min(unit.len().max(1)).min(line.len())..].to_owned()
            })
            .collect();
        let replaced = outdented.join("\n");
        if replaced == self.text[start..end] {
            return;
        }
        self.typing = false;
        self.edit(start..end, &replaced, cx);
        self.selection = start..start + replaced.len();
    }

    /// The line whose note sits under `position`, a point in the window.
    fn note_line_at(&self, position: Point<Pixels>) -> Option<usize> {
        let frame = self.frame?;
        let width = self.notes_width?;
        let notes = self.notes.as_ref()?;
        let bounds = frame.bounds;
        if position.x < bounds.origin.x
            || position.x >= bounds.origin.x + width
            || position.y < bounds.origin.y
            || position.y >= bounds.origin.y + bounds.size.height
        {
            return None;
        }
        let y = position.y - bounds.origin.y - frame.scroll.y;
        let line = (y / frame.line_height).floor() as usize;
        notes.of_line(line).map(|_| line)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(line) = self.note_line_at(event.position) {
            cx.emit(CodeEditorEvent::NoteClicked {
                line,
                position: event.position,
                button: event.button,
            });
            return;
        }
        if event.button != MouseButton::Left {
            return;
        }
        window.focus(&self.focus_handle, cx);
        let offset = self.offset_for_point(event.position, window, cx);
        self.goal_x = None;
        match event.click_count {
            2 => {
                self.selection = self.word_range(offset);
                self.reversed = false;
                self.after_caret_moved(cx);
            }
            count if count >= 3 => {
                let line = self.line_of(offset);
                self.selection = self.line_starts[line]..self.line_start(line + 1);
                self.reversed = false;
                self.after_caret_moved(cx);
            }
            _ => {
                self.selecting = true;
                if event.modifiers.shift {
                    self.select_to(offset, cx);
                } else {
                    self.move_to(offset, cx);
                }
            }
        }
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selecting && event.pressed_button == Some(MouseButton::Left) {
            let offset = self.offset_for_point(event.position, window, cx);
            self.select_to(offset, cx);
            return;
        }
        if self.notes.is_some() {
            let hovered = self.note_line_at(event.position);
            if hovered != self.hovered_note {
                self.hovered_note = hovered;
                cx.emit(CodeEditorEvent::NoteHovered {
                    line: hovered,
                    position: event.position,
                });
                cx.notify();
            }
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        offset_to_utf16(&self.text, range.start)..offset_to_utf16(&self.text, range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        offset_from_utf16(&self.text, range.start)..offset_from_utf16(&self.text, range.end)
    }

    /// The width of the notes and the line numbers, wide enough for the widest note and the
    /// last line number.
    fn gutter_width(
        &mut self,
        advance: Pixels,
        font: &Font,
        font_size: Pixels,
        window: &Window,
    ) -> Pixels {
        let digits = self.line_count().to_string().len().max(2);
        advance * digits as f32 + px(20.) + self.notes_width(font, font_size, window)
    }

    /// How wide the notes column is: as wide as its widest note at `font_size`, within
    /// limits.
    fn notes_width(&mut self, font: &Font, font_size: Pixels, window: &Window) -> Pixels {
        let Some(notes) = &self.notes else {
            return px(0.);
        };
        if let Some(width) = self.notes_width
            && self.notes_font_size == font_size
        {
            return width;
        }
        let widest = notes
            .notes
            .iter()
            .map(|note| {
                window
                    .text_system()
                    .shape_line(note.text.clone(), font_size, &[text_run(note, font)], None)
                    .width()
            })
            .fold(px(0.), Pixels::max);
        let width = (widest + NOTE_PADDING * 2.).clamp(px(60.), px(300.));
        self.notes_width = Some(width);
        self.notes_font_size = font_size;
        width
    }
}

fn text_run(note: &Note, font: &Font) -> gpui::TextRun {
    gpui::TextRun {
        len: note.text.len(),
        font: font.clone(),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

impl EntityInputHandler for CodeEditor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range);
        adjusted_range.replace(self.range_to_utf16(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selection),
            reversed: self.reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selection = self.range_from_utf16(&range);
        self.reversed = false;
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(range) = range {
            self.selection = self.range_from_utf16(&range);
            self.marked = None;
        }
        self.insert(new_text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.range_from_utf16(&range))
            .or(self.marked.clone())
            .unwrap_or(self.selection.clone());
        self.typing = false;
        self.edit(range.clone(), new_text, cx);
        self.marked = (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        if let Some(selected) = new_selected_range {
            let start = offset_to_utf16(&self.text, range.start);
            let inner = self.range_from_utf16(&(start + selected.start..start + selected.end));
            self.selection = inner;
        }
        self.typing = false;
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let frame = self.frame?;
        let range = self.range_from_utf16(&range);
        let line = self.line_of(range.start);
        let top = frame.bounds.origin.y + frame.scroll.y + frame.line_height * line as f32;
        let left = frame.text_left + frame.scroll.x;
        let start = self.x_of(range.start, window, cx);
        let end = self.x_of(range.end.max(range.start), window, cx);
        Some(Bounds::from_corners(
            point(left + start, top),
            point(left + end, top + frame.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let offset = self.offset_for_point(position, window, cx);
        Some(offset_to_utf16(&self.text, offset))
    }
}

/// What one frame paints, worked out before painting.
struct Layout {
    hitbox: Hitbox,
    gutter: Pixels,
    lines: Vec<(usize, ShapedLine, Expanded)>,
    selection: Vec<Bounds<Pixels>>,
    caret: Option<Bounds<Pixels>>,
    numbers: Vec<(usize, ShapedLine)>,
    /// The notes column, where the pointer turns into a hand.
    notes_hitbox: Option<Hitbox>,
    notes_width: Pixels,
    /// The note of each line on screen, with how strong the tint behind it is.
    notes: Vec<(usize, ShapedLine, f32)>,
}

impl Render for CodeEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let font = gpui::font(theme.mono_font.clone());
        let font_id = window.text_system().resolve_font(&font);
        let advance = window
            .text_system()
            .advance(font_id, theme.code_font_size, '0')
            .expect("the code font has digits")
            .width;
        let gutter = self.gutter_width(advance, &font, theme.code_font_size, window);
        let notes_width = self.notes_width(&font, theme.code_font_size, window);
        let line_end = |left: Pixels, columns: usize| left + advance * columns as f32;
        let own = line_end(gutter + TEXT_PADDING, self.widest);
        let widest = self
            .beside
            .map_or(own, |(left, columns)| own.max(line_end(left, columns)));
        let content = size(
            widest + TEXT_PADDING,
            theme.code_line_height * (self.line_count() as f32 + OVERSCROLL_LINES),
        );
        let mut context = KeyContext::default();
        context.add("TextInput");
        context.add("multiline");
        context.add("CodeEditor");
        let entity = cx.entity();
        let paint_entity = entity.clone();
        let focus = self.focus_handle.clone();
        let scrollbar = ui::vertical_scrollbar(
            ("editor-scrollbar", entity.entity_id()),
            &self.scroll,
            window,
            cx,
        );
        let horizontal = ui::horizontal_scrollbar(
            ("editor-scrollbar-x", entity.entity_id()),
            &self.scroll,
            window,
            cx,
        );
        let selector = entity.entity_id().as_u64();
        div()
            .debug_selector(move || format!("code-editor-{selector}"))
            .key_context(context)
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(theme.code_background)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::delete_to_line_start))
            .on_action(cx.listener(Self::move_left))
            .on_action(cx.listener(Self::move_right))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_action(cx.listener(Self::move_word_left))
            .on_action(cx.listener(Self::move_word_right))
            .on_action(cx.listener(Self::move_to_line_start))
            .on_action(cx.listener(Self::move_to_line_end))
            .on_action(cx.listener(Self::move_to_start))
            .on_action(cx.listener(Self::move_to_end))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_to_line_start))
            .on_action(cx.listener(Self::select_to_line_end))
            .on_action(cx.listener(Self::select_to_start))
            .on_action(cx.listener(Self::select_to_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::indent))
            .on_action(cx.listener(Self::outdent))
            .child(
                div()
                    .id(("editor-scroll", entity.entity_id()))
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .child(div().w(content.width).h(content.height)),
            )
            .child(
                canvas(
                    move |bounds, window, cx| {
                        prepaint(&entity, bounds, gutter, notes_width, window, cx)
                    },
                    move |bounds, layout, window, cx| {
                        paint(&paint_entity, &focus, bounds, layout, window, cx)
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(scrollbar)
            .child(horizontal)
    }
}

fn prepaint(
    entity: &Entity<CodeEditor>,
    bounds: Bounds<Pixels>,
    gutter: Pixels,
    notes_width: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> Layout {
    let theme = cx.theme().clone();
    let font = gpui::font(theme.mono_font.clone());
    let line_height = theme.code_line_height;
    let font_size = theme.code_font_size;
    let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
    let notes_hitbox = (notes_width > px(0.)).then(|| {
        window.insert_hitbox(
            Bounds::new(bounds.origin, size(notes_width, bounds.size.height)),
            HitboxBehavior::Normal,
        )
    });
    // Bring the caret into view when it moved since the last frame.
    let text_left = bounds.origin.x + gutter + TEXT_PADDING;
    entity.update(cx, |editor, cx| {
        if !editor.autoscroll {
            return;
        }
        editor.autoscroll = false;
        let cursor = editor.cursor();
        let line = editor.line_of(cursor);
        let x = editor.x_of(cursor, window, cx);
        let offset = editor.scroll.offset();
        let mut top = -offset.y;
        let mut left = -offset.x;
        let height = bounds.size.height;
        let width = bounds.size.width - gutter - TEXT_PADDING * 2.;
        let line_top = line_height * line as f32;
        if line_top < top {
            top = line_top;
        } else if line_top + line_height > top + height {
            top = line_top + line_height - height;
        }
        if x < left {
            left = (x - px(40.)).max(px(0.));
        } else if x > left + width {
            left = x - width + px(40.);
        }
        editor.scroll.set_offset(point(-left, -top));
    });
    let editor = entity.read(cx);
    let scroll = editor.scroll.offset();
    let first = ((-scroll.y / line_height).floor().max(0.)) as usize;
    let visible = (bounds.size.height / line_height).ceil() as usize + 1;
    let last = (first + visible).min(editor.line_count());
    let mut lines = Vec::with_capacity(last - first);
    for line in first..last {
        let (shaped, expanded) = editor.shaped(line, &font, &theme, window);
        lines.push((line, shaped, expanded));
    }
    let top_of = |line: usize| bounds.origin.y + scroll.y + line_height * line as f32;
    let x_of = |shaped: &ShapedLine, expanded: &Expanded, column: usize| {
        text_left + scroll.x + shaped.x_for_index(expanded.to_display(column))
    };
    let mut selection = Vec::new();
    let chosen = editor.selection.clone();
    if !chosen.is_empty() {
        for (line, shaped, expanded) in &lines {
            let range = editor.line_range(*line);
            if chosen.end < range.start || chosen.start > range.end {
                continue;
            }
            let start = chosen.start.max(range.start);
            let end = chosen.end.min(range.end).max(start);
            let from = x_of(shaped, expanded, start - range.start);
            let mut to = x_of(shaped, expanded, end - range.start);
            // A selected line break shows as a little room after the line.
            if chosen.end > range.end {
                to += px(6.);
            }
            if to > from {
                selection.push(Bounds::from_corners(
                    point(from, top_of(*line)),
                    point(to, top_of(*line) + line_height),
                ));
            }
        }
    }
    let cursor = editor.cursor();
    let cursor_line = editor.line_of(cursor);
    let caret =
        lines
            .iter()
            .find(|(line, _, _)| *line == cursor_line)
            .map(|(line, shaped, expanded)| {
                let column = cursor - editor.line_range(*line).start;
                let x = x_of(shaped, expanded, column);
                Bounds::new(
                    point(x, top_of(*line) + px(2.)),
                    size(px(1.5), line_height - px(4.)),
                )
            });
    let numbers = (first..last)
        .map(|line| {
            let label: SharedString = (line + 1).to_string().into();
            let color = if line == cursor_line {
                theme.line_number_active
            } else {
                theme.line_number
            };
            let run = gpui::TextRun {
                len: label.len(),
                font: font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            (
                line,
                window
                    .text_system()
                    .shape_line(label, font_size, &[run], None),
            )
        })
        .collect();
    let notes = match &editor.notes {
        Some(notes) => (first..last)
            .filter_map(|line| {
                let note = notes.of_line(line)?;
                let run = gpui::TextRun {
                    color: theme.text_secondary,
                    ..text_run(note, &font)
                };
                let shaped =
                    window
                        .text_system()
                        .shape_line(note.text.clone(), font_size, &[run], None);
                Some((line, shaped, note.heat))
            })
            .collect(),
        None => Vec::new(),
    };
    let layout = Layout {
        hitbox,
        gutter,
        lines,
        selection,
        caret,
        numbers,
        notes_hitbox,
        notes_width,
        notes,
    };
    entity.update(cx, |editor, _| {
        editor.frame = Some(Frame {
            bounds,
            text_left,
            scroll,
            line_height,
        });
    });
    layout
}

fn paint(
    entity: &Entity<CodeEditor>,
    focus: &FocusHandle,
    bounds: Bounds<Pixels>,
    layout: Layout,
    window: &mut Window,
    cx: &mut App,
) {
    let theme = cx.theme().clone();
    let focused = focus.is_focused(window);
    let editor = entity.read(cx);
    let scroll = editor.scroll.offset();
    let cursor_line = editor.line_of(editor.cursor());
    let cursor_visible = editor.cursor_visible;
    let marks = editor.marks.clone();
    let read_only = editor.read_only;
    let note_of = |line: usize| {
        editor
            .notes
            .as_ref()
            .and_then(|notes| notes.lines.get(line).copied().flatten())
    };
    let hovered_note = editor.hovered_note.and_then(note_of);
    let note_rows: Vec<Option<u32>> = layout
        .notes
        .iter()
        .map(|(line, ..)| note_of(*line))
        .collect();
    let line_height = theme.code_line_height;
    let line_top = |line: usize| bounds.origin.y + scroll.y + line_height * line as f32;
    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
        for (line, _, _) in &layout.lines {
            let top = line_top(*line);
            let row = Bounds::new(
                point(bounds.origin.x, top),
                size(bounds.size.width, line_height),
            );
            if let Some(mark) = marks
                .iter()
                .find(|mark| mark.lines.contains(&(*line as u32)))
            {
                window.paint_quad(fill(row, mark.background));
            } else if focused && *line == cursor_line {
                window.paint_quad(fill(row, theme.hover));
            }
        }
        for rect in &layout.selection {
            window.paint_quad(fill(*rect, theme.text_selection));
        }
        let text_left = bounds.origin.x + layout.gutter + TEXT_PADDING + scroll.x;
        window.with_content_mask(
            Some(gpui::ContentMask {
                bounds: Bounds::from_corners(
                    point(bounds.origin.x + layout.gutter, bounds.origin.y),
                    bounds.bottom_right(),
                ),
            }),
            |window| {
                for (line, shaped, _) in &layout.lines {
                    shaped
                        .paint(
                            point(text_left, line_top(*line)),
                            line_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        )
                        .ok();
                }
                if focused
                    && cursor_visible
                    && let Some(caret) = layout.caret
                {
                    window.paint_quad(fill(caret, theme.accent));
                }
            },
        );
        let gutter = Bounds::new(bounds.origin, size(layout.gutter, bounds.size.height));
        window.paint_quad(fill(gutter, theme.code_background));
        for ((line, shaped, heat), note) in layout.notes.iter().zip(&note_rows) {
            let row = Bounds::new(
                point(bounds.origin.x, line_top(*line)),
                size(layout.notes_width, line_height),
            );
            window.paint_quad(fill(row, theme.brand.opacity(0.05 + 0.27 * heat)));
            if hovered_note.is_some() && *note == hovered_note {
                window.paint_quad(fill(row, theme.hover));
            }
            window.with_content_mask(Some(gpui::ContentMask { bounds: row }), |window| {
                shaped
                    .paint(
                        point(bounds.origin.x + NOTE_PADDING, line_top(*line)),
                        line_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();
            });
        }
        if layout.notes_width > px(0.) {
            window.paint_quad(fill(
                Bounds::new(
                    point(bounds.origin.x + layout.notes_width, bounds.origin.y),
                    size(px(1.), bounds.size.height),
                ),
                theme.border,
            ));
        }
        for (line, number) in &layout.numbers {
            let x = bounds.origin.x + layout.gutter - px(12.) - number.width();
            number
                .paint(
                    point(x, line_top(*line)),
                    line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .ok();
        }
    });
    window.set_cursor_style(CursorStyle::IBeam, &layout.hitbox);
    if let Some(notes) = &layout.notes_hitbox {
        window.set_cursor_style(CursorStyle::PointingHand, notes);
    }
    if focused && !read_only {
        window.handle_input(focus, ElementInputHandler::new(bounds, entity.clone()), cx);
    }
    let hitbox = layout.hitbox.clone();
    let down = entity.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
            down.update(cx, |editor, cx| editor.on_mouse_down(event, window, cx));
        }
    });
    let moved = entity.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble {
            moved.update(cx, |editor, cx| editor.on_mouse_move(event, window, cx));
        }
    });
    let up = entity.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
            up.update(cx, |editor, cx| editor.on_mouse_up(event, window, cx));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_break_starts_a_line() {
        assert_eq!(line_starts("a\nbc\n"), [0, 2, 5]);
        assert_eq!(line_starts(""), [0]);
    }
}
