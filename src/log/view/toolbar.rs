use std::path::Path;

use gpui::{
    AnyElement, Context, Entity, IntoElement, SharedString, Window, canvas, div, prelude::*, px,
};
use rustc_hash::FxHashMap;
use ui::{
    ActiveTheme, Button, Icon, IconName, InputField, Menu, Picker, PickerEvent, PickerOption, Popup,
};
use vcs::graph::SortMode;

use super::LogView;
use crate::i18n::{fill, t};
use crate::log::branches::collect_items;
use crate::log::model::RefKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterKind {
    Branch,
    User,
    Date,
    Path,
}

impl FilterKind {
    fn slot(self) -> usize {
        match self {
            FilterKind::Branch => 0,
            FilterKind::User => 1,
            FilterKind::Date => 2,
            FilterKind::Path => 3,
        }
    }

    fn label(self) -> &'static str {
        match self {
            FilterKind::Branch => t().filter_branch,
            FilterKind::User => t().filter_user,
            FilterKind::Date => t().filter_date,
            FilterKind::Path => t().filter_path,
        }
    }
}

const DAY: i64 = 86_400;

fn date_presets() -> [(&'static str, Option<i64>); 5] {
    [
        (t().date_any, None),
        (t().date_day, Some(DAY)),
        (t().date_week, Some(7 * DAY)),
        (t().date_month, Some(30 * DAY)),
        (t().date_year, Some(365 * DAY)),
    ]
}

impl LogView {
    pub(super) fn render_toolbar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let filters = self.filters.clone();
        let regex_on = filters.regex;
        let case_on = filters.match_case;
        let text_field = InputField::new(&self.text_filter)
            .icon(IconName::Search)
            .height(px(26.))
            .trailing(
                Button::new("filter-regex")
                    .ghost()
                    .small()
                    .icon(IconName::Regex)
                    .selected(regex_on)
                    .tooltip(t().regex_tooltip)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let mut filters = this.filters.clone();
                        filters.regex = !filters.regex;
                        this.set_filters(filters, cx);
                    })),
            )
            .trailing(
                Button::new("filter-case")
                    .ghost()
                    .small()
                    .icon(IconName::CaseSensitive)
                    .selected(case_on)
                    .tooltip(t().match_case_tooltip)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let mut filters = this.filters.clone();
                        filters.match_case = !filters.match_case;
                        this.set_filters(filters, cx);
                    })),
            );

        let since_label = filters.since.map(|since| {
            date_presets()
                .into_iter()
                .find(|(_, span)| *span == Some(since_span(since)))
                .map(|(label, _)| label.to_owned())
                .unwrap_or_default()
        });
        let path_value = summary(&filters.paths);
        let branch_value = summary(&filters.branches);
        let user_value = self.user_summary(cx);

        let show_branches = self.show_branches;
        div()
            .flex()
            .flex_wrap()
            .flex_none()
            .items_center()
            .min_h(px(38.))
            .px(px(8.))
            .py(px(5.))
            .gap(px(4.))
            .border_b_1()
            .border_color(theme.border)
            .child(
                Button::new("toggle-branches")
                    .ghost()
                    .small()
                    .icon(IconName::ListTree)
                    .selected(show_branches)
                    .tooltip(t().toggle_branches)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_branches = !this.show_branches;
                        this.save_layout(cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(140.))
                    .max_w(px(280.))
                    .child(text_field),
            )
            .child(self.filter_button(FilterKind::Branch, branch_value, cx))
            .child(self.filter_button(FilterKind::User, user_value, cx))
            .child(self.filter_button(FilterKind::Date, since_label, cx))
            .child(self.filter_button(FilterKind::Path, path_value, cx))
            .child(div().flex_1())
            .when(self.is_filtering(), |this| {
                this.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.text_muted)
                        .child(t().filtering),
                )
            })
            .when(!self.filters.is_empty(), |this| {
                this.child(
                    Button::new("clear-filters")
                        .ghost()
                        .small()
                        .icon(IconName::X)
                        .tooltip(t().clear_filter)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.text_filter
                                .update(cx, |input, cx| input.replace("", window, cx));
                            this.text_debounce = None;
                            this.set_filters(Default::default(), cx);
                        })),
                )
            })
            .child(
                Button::new("view-options")
                    .ghost()
                    .small()
                    .icon(IconName::SlidersHorizontal)
                    .tooltip(t().view_options)
                    .on_click(cx.listener(|this, event: &gpui::ClickEvent, window, cx| {
                        this.open_view_options(event.position(), window, cx)
                    })),
            )
            .into_any_element()
    }

    fn filter_button(
        &self,
        kind: FilterKind,
        value: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let bounds = self.filter_bounds.clone();
        let slot = kind.slot();
        let active = value.is_some();
        let text: SharedString = match &value {
            Some(value) => fill(
                t().filter_value,
                &[("name", &kind.label()), ("value", value)],
            )
            .into(),
            None => kind.label().into(),
        };
        div()
            .id(("filter", slot))
            .debug_selector(move || format!("filter-{slot}"))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(26.))
            .px(px(8.))
            .max_w(px(220.))
            .rounded(theme.radius)
            .cursor_pointer()
            .text_size(px(12.))
            .when(active, |this| {
                this.bg(theme.accent_soft).text_color(theme.accent_text)
            })
            .when(!active, |this| {
                this.text_color(theme.text_secondary)
                    .hover(|style| style.bg(theme.hover))
            })
            .child(
                canvas(
                    move |area, _, _| bounds.borrow_mut()[slot] = area,
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(div().truncate().child(text))
            .child(Icon::new(IconName::ChevronDown).size(px(12.)))
            .on_click(cx.listener(move |this, _, window, cx| this.open_filter(kind, window, cx)))
            .into_any_element()
    }

    /// Opens the dropdown of one of the filters below its button.
    pub fn open_filter(&mut self, kind: FilterKind, window: &mut Window, cx: &mut Context<Self>) {
        match kind {
            FilterKind::Date => self.open_date_filter(window, cx),
            FilterKind::Branch => {
                let picker = self.branch_picker(window, cx);
                self.show_picker(kind, picker, window, cx);
            }
            FilterKind::User => {
                let picker = self.user_picker(window, cx);
                self.show_picker(kind, picker, window, cx);
            }
            FilterKind::Path => {
                let picker = self.path_picker(window, cx);
                self.show_picker(kind, picker, window, cx);
            }
        }
    }

    fn show_picker(
        &mut self,
        kind: FilterKind,
        picker: Option<Entity<Picker>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = picker else {
            return;
        };
        let subscription = cx.subscribe(&picker, move |this, _, event: &PickerEvent, cx| {
            let PickerEvent::Changed(values) = event;
            let values: Vec<String> = values.iter().map(|value| value.to_string()).collect();
            let mut filters = this.filters.clone();
            match kind {
                FilterKind::Branch => filters.branches = values,
                FilterKind::User => filters.users = values,
                FilterKind::Path => filters.paths = values,
                FilterKind::Date => {}
            }
            this.set_filters(filters, cx);
        });
        self.popup_subscription = Some(subscription);
        let target = self.filter_bounds.borrow()[kind.slot()];
        self.popup = Some(Popup::below(
            picker,
            target,
            |this: &mut LogView| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    fn branch_picker(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Picker>> {
        let data = self.data.clone()?;
        let mut options = vec![PickerOption::new("HEAD", "HEAD").icon(IconName::Crosshair)];
        for item in collect_items(&data, self.project.read(cx).favorites()) {
            let icon = match item.kind {
                RefKind::Tag => IconName::Tag,
                RefKind::Remote => IconName::Cloud,
                _ => IconName::GitBranch,
            };
            options.push(PickerOption::new(item.name.clone(), item.name.clone()).icon(icon));
        }
        let chosen = self
            .filters
            .branches
            .iter()
            .map(|name| name.clone().into())
            .collect();
        Some(cx.new(|cx| {
            Picker::new(
                options,
                chosen,
                true,
                t().search_branches,
                t().no_search_results,
                window,
                cx,
            )
        }))
    }

    fn user_picker(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Picker>> {
        let data = self.data.clone()?;
        let mut counts: FxHashMap<String, (String, usize)> = FxHashMap::default();
        for node in 0..data.nodes.len() as u32 {
            let (_, commit) = data.commit(node);
            let entry = counts
                .entry(commit.author.email.to_lowercase())
                .or_insert_with(|| (commit.author.name.clone(), 0));
            entry.1 += 1;
        }
        let me = self
            .project
            .read(cx)
            .repos()
            .first()
            .and_then(|state| state.repo.user_email())
            .map(|email| email.to_lowercase());
        let mut people: Vec<(String, String, usize)> = counts
            .into_iter()
            .map(|(email, (name, count))| (email, name, count))
            .collect();
        people.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        if let Some(me) = &me
            && let Some(position) = people.iter().position(|person| &person.0 == me)
        {
            let person = people.remove(position);
            people.insert(0, person);
        }
        let options = people
            .into_iter()
            .map(|(email, name, count)| {
                let label = if me.as_ref() == Some(&email) {
                    format!("{}（{name}）", t().me)
                } else {
                    name
                };
                PickerOption::new(email.clone(), label)
                    .detail(fill(t().commit_count, &[("count", &count)]))
                    .icon(IconName::User)
            })
            .collect();
        let chosen = self
            .filters
            .users
            .iter()
            .map(|user| user.clone().into())
            .collect();
        Some(cx.new(|cx| {
            Picker::new(
                options,
                chosen,
                true,
                t().search_users,
                t().no_search_results,
                window,
                cx,
            )
            .width(px(340.))
        }))
    }

    fn path_picker(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Picker>> {
        let appearance = cx.theme().appearance;
        let project = self.project.read(cx);
        let root = project.root().to_path_buf();
        let mut options = Vec::new();
        for state in project.repos() {
            let Some(head) = state.refs.head.target() else {
                continue;
            };
            let prefix = state
                .repo
                .root()
                .strip_prefix(&root)
                .map(Path::to_path_buf)
                .unwrap_or_default();
            let paths = vcs::tree::paths(&state.repo.gix(), head).ok()?;
            for entry in paths {
                let path = prefix.join(&entry.path).to_string_lossy().into_owned();
                let option = PickerOption::new(path.clone(), path.clone());
                options.push(if entry.folder {
                    option.icon(IconName::Folder)
                } else {
                    option.image(crate::file_icon::kind_of(&path).image(appearance))
                });
            }
        }
        let chosen = self
            .filters
            .paths
            .iter()
            .map(|path| path.clone().into())
            .collect();
        Some(cx.new(|cx| {
            Picker::new(
                options,
                chosen,
                true,
                t().search_paths,
                t().no_search_results,
                window,
                cx,
            )
            .width(px(420.))
        }))
    }

    fn open_date_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        let current = self.filters.since.map(since_span);
        let menu = Menu::build(window, cx, |mut menu| {
            for (label, span) in date_presets() {
                let view = view.clone();
                menu = menu.toggle(label, current == span, move |_, cx| {
                    view.update(cx, |this, cx| {
                        let mut filters = this.filters.clone();
                        filters.since = span.map(|span| chrono::Utc::now().timestamp() - span);
                        this.set_filters(filters, cx);
                    })
                });
            }
            menu
        });
        let target = self.filter_bounds.borrow()[FilterKind::Date.slot()];
        self.popup_subscription = None;
        self.popup = Some(Popup::below(
            menu,
            target,
            |this: &mut LogView| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    fn open_view_options(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity();
        let options = self.options;
        let log = crate::settings::get(cx).log;
        let menu = Menu::build(window, cx, |menu| {
            let by_branch = view.clone();
            let by_date = view.clone();
            let long = view.clone();
            let flip = |change: fn(&mut crate::settings::LogSettings)| {
                move |_: &mut Window, cx: &mut gpui::App| {
                    crate::settings::update(cx, |settings| change(&mut settings.log))
                }
            };
            menu.toggle(
                t().sort_by_branch,
                options.sort == SortMode::Standard,
                move |_, cx| by_branch.update(cx, |this, cx| this.set_sort(SortMode::Standard, cx)),
            )
            .toggle(
                t().sort_by_date,
                options.sort == SortMode::Date,
                move |_, cx| by_date.update(cx, |this, cx| this.set_sort(SortMode::Date, cx)),
            )
            .separator()
            .toggle(
                t().compact_references,
                log.compact_references,
                flip(|log| log.compact_references = !log.compact_references),
            )
            .toggle(
                t().tag_names,
                log.tag_names,
                flip(|log| log.tag_names = !log.tag_names),
            )
            .toggle(
                t().show_long_edges,
                options.show_long_edges,
                move |_, cx| {
                    long.update(cx, |this, cx| {
                        this.options.show_long_edges = !this.options.show_long_edges;
                        this.save_layout(cx);
                        this.rebuild_snapshot(cx);
                    })
                },
            )
            .toggle(
                t().commit_time,
                log.commit_time,
                flip(|log| log.commit_time = !log.commit_time),
            )
            .toggle(
                t().references_left,
                log.references_left,
                flip(|log| log.references_left = !log.references_left),
            )
            .submenu(t().visible_columns, |menu| {
                menu.toggle(
                    t().author,
                    log.columns.author,
                    flip(|log| log.columns.author = !log.columns.author),
                )
                .toggle(
                    t().column_hash,
                    log.columns.hash,
                    flip(|log| log.columns.hash = !log.columns.hash),
                )
                .toggle(
                    t().column_date,
                    log.columns.date,
                    flip(|log| log.columns.date = !log.columns.date),
                )
                .toggle(
                    t().column_signature,
                    log.columns.signature,
                    flip(|log| log.columns.signature = !log.columns.signature),
                )
            })
            .separator()
            .toggle(
                t().diff_preview_option,
                log.diff_preview,
                flip(|log| log.diff_preview = !log.diff_preview),
            )
            .toggle(
                t().changes_from_parents,
                log.changes_from_parents,
                flip(|log| log.changes_from_parents = !log.changes_from_parents),
            )
        });
        self.popup_subscription = None;
        self.popup = Some(Popup::at(
            menu,
            position,
            |this: &mut LogView| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    fn set_sort(&mut self, sort: SortMode, cx: &mut Context<Self>) {
        if self.options.sort != sort {
            self.options.sort = sort;
            self.save_layout(cx);
            self.rebuild_snapshot(cx);
        }
    }

    fn user_summary(&self, cx: &Context<Self>) -> Option<String> {
        let first = self.filters.users.first()?;
        let data = self.data.as_ref()?;
        let me = self
            .project
            .read(cx)
            .repos()
            .first()
            .and_then(|state| state.repo.user_email())
            .map(|email| email.to_lowercase());
        let name = if me.as_deref() == Some(first.as_str()) {
            t().me.to_owned()
        } else {
            data.repos
                .iter()
                .flat_map(|history| history.store.people())
                .find(|person| person.email.to_lowercase() == *first)
                .map(|person| person.name.clone())
                .unwrap_or_else(|| first.clone())
        };
        let names: Vec<String> = std::iter::once(name)
            .chain(self.filters.users[1..].iter().cloned())
            .collect();
        summary(&names)
    }
}

/// How far back the date filter reaches, rounded to the presets.
fn since_span(since: i64) -> i64 {
    let span = chrono::Utc::now().timestamp() - since;
    date_presets()
        .into_iter()
        .filter_map(|(_, preset)| preset)
        .min_by_key(|preset| (preset - span).abs())
        .unwrap_or(span)
}

/// "value" for one value, "value and N more" for several.
fn summary(values: &[String]) -> Option<String> {
    let first = values.first()?;
    Some(if values.len() == 1 {
        first.clone()
    } else {
        format!("{first} +{}", values.len() - 1)
    })
}
