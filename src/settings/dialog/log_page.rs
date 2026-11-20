use gpui::{Context, IntoElement, div, prelude::*, px};
use ui::Radio;

use super::{SettingsDialog, group, indented};
use crate::i18n::t;
use crate::settings::{Columns, PreviewPlace};

/// A box for a column: its label, whether the column shows, and the setting it turns on
/// or off.
type ColumnChoice = (&'static str, bool, fn(&mut Columns) -> &mut bool);

/// Which list of commits a choice on the page belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Log,
    FileHistory,
}

impl List {
    fn prefix(self) -> &'static str {
        match self {
            List::Log => "settings-log",
            List::FileHistory => "settings-history",
        }
    }
}

fn columns_of(this: &mut SettingsDialog, list: List) -> &mut Columns {
    match list {
        List::Log => &mut this.log.columns,
        List::FileHistory => &mut this.file_history.columns,
    }
}

fn preview_of(this: &mut SettingsDialog, list: List) -> (&mut bool, &mut PreviewPlace) {
    match list {
        List::Log => (&mut this.log.diff_preview, &mut this.log.diff_preview_place),
        List::FileHistory => (
            &mut this.file_history.diff_preview,
            &mut this.file_history.diff_preview_place,
        ),
    }
}

impl SettingsDialog {
    /// The box that shows the difference preview of `list` and where it goes.
    fn preview_choice(&self, list: List, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (shown, place) = match list {
            List::Log => (self.log.diff_preview, self.log.diff_preview_place),
            List::FileHistory => (
                self.file_history.diff_preview,
                self.file_history.diff_preview_place,
            ),
        };
        let prefix = list.prefix();
        let place_choice = |label: &'static str,
                            choice: PreviewPlace,
                            id: &'static str,
                            cx: &mut Context<Self>| {
            Radio::new(id, place == choice)
                .label(label)
                .disabled(!shown)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change(|this| *preview_of(this, list).1 = choice, cx)
                }))
        };
        let (bottom, right) = match list {
            List::Log => ("settings-log-preview-bottom", "settings-log-preview-right"),
            List::FileHistory => (
                "settings-history-preview-bottom",
                "settings-history-preview-right",
            ),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(self.toggle(
                match list {
                    List::Log => "settings-log-preview",
                    List::FileHistory => "settings-history-preview",
                },
                t().diff_preview_option,
                shown,
                cx,
                move |this| {
                    let (shown, _) = preview_of(this, list);
                    *shown = !*shown;
                },
            ))
            .child(
                indented().child(
                    div()
                        .debug_selector(move || format!("{prefix}-preview-place"))
                        .flex()
                        .items_center()
                        .gap(px(18.))
                        .when(!shown, |this| this.opacity(0.45))
                        .child(t().preview_place)
                        .child(place_choice(
                            t().place_bottom,
                            PreviewPlace::Bottom,
                            bottom,
                            cx,
                        ))
                        .child(place_choice(
                            t().place_right,
                            PreviewPlace::Right,
                            right,
                            cx,
                        )),
                ),
            )
    }

    /// The boxes that choose the columns of `list`.
    fn column_choices(&self, list: List, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let columns = match list {
            List::Log => self.log.columns,
            List::FileHistory => self.file_history.columns,
        };
        let ids: [&'static str; 4] = match list {
            List::Log => [
                "settings-log-author",
                "settings-log-hash",
                "settings-log-date",
                "settings-log-signature",
            ],
            List::FileHistory => [
                "settings-history-author",
                "settings-history-hash",
                "settings-history-date",
                "settings-history-signature",
            ],
        };
        let choices: [ColumnChoice; 4] = [
            (t().author, columns.author, |columns| &mut columns.author),
            (t().column_hash, columns.hash, |columns| &mut columns.hash),
            (t().column_date, columns.date, |columns| &mut columns.date),
            (t().column_signature, columns.signature, |columns| {
                &mut columns.signature
            }),
        ];
        let mut boxes = indented();
        for ((label, checked, field), id) in choices.into_iter().zip(ids) {
            boxes = boxes.child(self.toggle(id, label, checked, cx, move |this| {
                let value = field(columns_of(this, list));
                *value = !*value;
            }));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(t().visible_columns)
            .child(boxes)
    }

    pub(super) fn render_log(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let log = self.log;
        let history = self.file_history;
        let view = group(t().view_options, cx)
            .child(self.toggle(
                "settings-log-compact",
                t().compact_references,
                log.compact_references,
                cx,
                |this| this.log.compact_references = !this.log.compact_references,
            ))
            .child(self.toggle(
                "settings-log-tag-names",
                t().tag_names,
                log.tag_names,
                cx,
                |this| this.log.tag_names = !this.log.tag_names,
            ))
            .child(self.toggle(
                "settings-log-commit-time",
                t().commit_time,
                log.commit_time,
                cx,
                |this| this.log.commit_time = !this.log.commit_time,
            ))
            .child(self.toggle(
                "settings-log-references-left",
                t().references_left,
                log.references_left,
                cx,
                |this| this.log.references_left = !this.log.references_left,
            ))
            .child(self.toggle(
                "settings-log-parents",
                t().changes_from_parents,
                log.changes_from_parents,
                cx,
                |this| this.log.changes_from_parents = !this.log.changes_from_parents,
            ))
            .child(self.preview_choice(List::Log, cx))
            .child(self.column_choices(List::Log, cx));
        let file_history = group(t().file_history_group, cx)
            .child(self.toggle(
                "settings-history-details",
                t().history_details,
                history.details,
                cx,
                |this| this.file_history.details = !this.file_history.details,
            ))
            .child(self.toggle(
                "settings-history-file-names",
                t().history_file_names,
                history.file_names,
                cx,
                |this| this.file_history.file_names = !this.file_history.file_names,
            ))
            .child(self.preview_choice(List::FileHistory, cx))
            .child(self.column_choices(List::FileHistory, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(view)
            .child(file_history)
    }
}
