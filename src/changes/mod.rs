pub mod actions;
pub mod changelist_dialogs;
pub mod commit;
pub mod lists;
pub mod model;
pub mod panel;
pub mod rollback;

use std::rc::Rc;

use gpui::{App, FontWeight, IntoElement, Window, div, prelude::*, px};
use ui::ActiveTheme;

use crate::i18n::t;

/// Which panel the left column shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LeftTab {
    #[default]
    /// The changes to commit.
    Commit,
    Stash,
}

/// Switches the left column to a tab.
pub type TabHandler = Rc<dyn Fn(LeftTab, &mut Window, &mut App)>;

/// The tabs over the left column: the changes to commit and the stashes, with how many
/// stashes there are.
pub fn left_tabs(
    active: LeftTab,
    stashes: usize,
    on_select: TabHandler,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme().clone();
    let tab = |tab: LeftTab, label: String| {
        let selected = tab == active;
        let on_select = on_select.clone();
        let id = match tab {
            LeftTab::Commit => "commit",
            LeftTab::Stash => "stash",
        };
        div()
            .id(("left-tab", tab as usize))
            .debug_selector(move || format!("left-tab-{id}"))
            .flex()
            .items_center()
            .h(px(26.))
            .px(px(8.))
            .rounded(px(5.))
            .when(selected, |this| {
                this.font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
            })
            .when(!selected, |this| {
                this.text_color(theme.text_muted)
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover).text_color(theme.text_secondary))
            })
            .child(label)
            .on_click(move |_, window, cx| on_select(tab, window, cx))
    };
    let stash_label = if stashes > 0 {
        format!("{} {stashes}", t().stash)
    } else {
        t().stash.to_owned()
    };
    div()
        .flex_1()
        .flex()
        .items_center()
        .gap(px(2.))
        .ml(px(-8.))
        .child(tab(LeftTab::Commit, t().commit_panel.to_owned()))
        .child(tab(LeftTab::Stash, stash_label))
}
