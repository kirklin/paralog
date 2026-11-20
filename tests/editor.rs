use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use paralog::editor::{CodeEditor, CodeEditorEvent};
use syntax::Language;

const SOURCE: &str = "fn main() {\n    let x = 1;\n}\n";

/// The changes an editor reported: the bytes replaced and how many took their place.
type Edits = Rc<RefCell<Vec<(Range<usize>, usize)>>>;

/// An editor of `text` in a window of its own, focused, with the changes it reports.
fn open<'a>(
    text: &str,
    cx: &'a mut TestAppContext,
) -> (Entity<CodeEditor>, Edits, &'a mut VisualTestContext) {
    cx.update(|cx| {
        ui::init(cx);
        paralog::editor::bind_keys(cx);
    });
    let text = text.to_owned();
    let (editor, cx) = cx
        .add_window_view(move |window, cx| CodeEditor::new(text, Some(Language::Rust), window, cx));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let recorded = edits.clone();
    cx.update(|_, cx| {
        cx.subscribe(&editor, move |_, event: &CodeEditorEvent, _| {
            if let CodeEditorEvent::Edited { old, new_len } = event {
                recorded.borrow_mut().push((old.clone(), *new_len))
            }
        })
        .detach();
    });
    editor.update_in(cx, |editor, window, cx| {
        window.focus(&editor.focus_handle(cx), cx)
    });
    cx.run_until_parked();
    (editor, edits, cx)
}

fn text(editor: &Entity<CodeEditor>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, _| editor.text().to_owned())
}

fn caret_at(editor: &Entity<CodeEditor>, offset: usize, cx: &mut VisualTestContext) {
    editor.update(cx, |editor, cx| editor.move_caret(offset, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn typing_inserts_at_the_caret_and_a_new_line_keeps_the_indentation(cx: &mut TestAppContext) {
    let (editor, edits, cx) = open(SOURCE, cx);
    caret_at(&editor, SOURCE.find("1;").unwrap() + 2, cx);
    cx.simulate_keystrokes("enter");
    cx.simulate_input("let y = 2;");
    assert_eq!(
        text(&editor, cx),
        "fn main() {\n    let x = 1;\n    let y = 2;\n}\n"
    );
    let first = SOURCE.find("1;").unwrap() + 2;
    assert_eq!(edits.borrow()[0], (first..first, 5));
}

#[gpui::test]
fn undo_takes_back_a_run_of_typing_in_one_step(cx: &mut TestAppContext) {
    let (editor, _, cx) = open(SOURCE, cx);
    caret_at(&editor, 0, cx);
    cx.simulate_input("pub ");
    cx.simulate_keystrokes("right");
    cx.simulate_input("x");
    assert_eq!(text(&editor, cx), format!("pub fx{}", &SOURCE[1..]));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&editor, cx), format!("pub {SOURCE}"));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&editor, cx), SOURCE);
    cx.simulate_keystrokes("cmd-shift-z");
    assert_eq!(text(&editor, cx), format!("pub {SOURCE}"));
}

#[gpui::test]
fn typing_replaces_what_is_selected(cx: &mut TestAppContext) {
    let (editor, edits, cx) = open(SOURCE, cx);
    caret_at(&editor, 3, cx);
    cx.simulate_keystrokes("shift-right shift-right shift-right shift-right");
    cx.simulate_input("start");
    assert_eq!(text(&editor, cx), SOURCE.replacen("main", "start", 1));
    assert_eq!(edits.borrow().first().cloned(), Some((3..7, 1)));
}

#[gpui::test]
fn tab_indents_the_selected_lines_and_shift_tab_takes_it_back(cx: &mut TestAppContext) {
    let (editor, _, cx) = open(SOURCE, cx);
    caret_at(&editor, 0, cx);
    cx.simulate_keystrokes("shift-down shift-down");
    cx.simulate_keystrokes("tab");
    assert_eq!(
        text(&editor, cx),
        "    fn main() {\n        let x = 1;\n}\n"
    );
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(text(&editor, cx), SOURCE);
}

#[gpui::test]
fn copying_without_a_selection_takes_the_whole_line(cx: &mut TestAppContext) {
    let (editor, _, cx) = open(SOURCE, cx);
    caret_at(&editor, SOURCE.find("let").unwrap(), cx);
    cx.simulate_keystrokes("cmd-x");
    assert_eq!(text(&editor, cx), "fn main() {\n}\n");
    caret_at(&editor, 0, cx);
    cx.simulate_keystrokes("cmd-v");
    assert_eq!(text(&editor, cx), "    let x = 1;\nfn main() {\n}\n");
}

#[gpui::test]
fn undo_reports_just_the_bytes_that_changed_back(cx: &mut TestAppContext) {
    let (editor, edits, cx) = open(SOURCE, cx);
    caret_at(&editor, SOURCE.len(), cx);
    cx.simulate_input("// end");
    assert_eq!(editor.read_with(cx, |editor, _| editor.line_count()), 4);
    edits.borrow_mut().clear();
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&editor, cx), SOURCE);
    assert_eq!(*edits.borrow(), [(SOURCE.len()..SOURCE.len() + 6, 0)]);
}
