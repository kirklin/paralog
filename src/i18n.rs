use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locale {
    ZhCn,
    En,
}

static LOCALE: AtomicU8 = AtomicU8::new(0);

pub fn set_locale(locale: Locale) {
    LOCALE.store(locale as u8, Ordering::Relaxed);
}

pub fn locale() -> Locale {
    match LOCALE.load(Ordering::Relaxed) {
        0 => Locale::ZhCn,
        _ => Locale::En,
    }
}

/// The locale of the system, Chinese for any Chinese setting and English otherwise.
pub fn system_locale() -> Locale {
    match sys_locale::get_locale() {
        Some(tag) if tag.to_ascii_lowercase().starts_with("zh") => Locale::ZhCn,
        _ => Locale::En,
    }
}

/// The interface text of the current locale.
pub fn t() -> &'static Strings {
    match locale() {
        Locale::ZhCn => &ZH_CN,
        Locale::En => &EN,
    }
}

/// Replaces each `{name}` in `pattern` with its value.
pub fn fill(pattern: &str, values: &[(&str, &dyn std::fmt::Display)]) -> String {
    let mut text = pattern.to_owned();
    for (name, value) in values {
        text = text.replace(&format!("{{{name}}}"), &value.to_string());
    }
    assert!(
        !text.contains('{'),
        "the pattern {pattern:?} names a value that was not given"
    );
    text
}

pub struct Strings {
    pub app_name: &'static str,
    pub repository_count: &'static str,
    pub tab_log: &'static str,
    pub loading: &'static str,
    pub loading_history: &'static str,
    pub no_commits: &'static str,
    pub no_commits_detail: &'static str,
    pub no_matching_commits: &'static str,
    pub load_failed: &'static str,

    pub filter_text_placeholder: &'static str,
    pub filter_branch: &'static str,
    pub filter_user: &'static str,
    pub filter_date: &'static str,
    pub filter_path: &'static str,
    pub regex_tooltip: &'static str,
    pub match_case_tooltip: &'static str,
    pub refresh: &'static str,
    pub filtering: &'static str,
    pub filter_failed: &'static str,
    pub clear_filter: &'static str,
    pub no_search_results: &'static str,
    pub search_branches: &'static str,
    pub search_users: &'static str,
    pub search_paths: &'static str,
    pub me: &'static str,
    pub commit_count: &'static str,
    pub date_any: &'static str,
    pub date_day: &'static str,
    pub date_week: &'static str,
    pub date_month: &'static str,
    pub date_year: &'static str,
    pub filter_value: &'static str,
    pub view_options: &'static str,
    pub sort_by_branch: &'static str,
    pub sort_by_date: &'static str,
    pub show_long_edges: &'static str,

    pub branches_placeholder: &'static str,
    pub head_current: &'static str,
    pub local: &'static str,
    pub remote: &'static str,
    pub tags: &'static str,
    pub ahead_tooltip: &'static str,
    pub behind_tooltip: &'static str,

    pub select_commit: &'static str,
    pub commits_selected: &'static str,
    pub details_by: &'static str,
    pub details_committed_by: &'static str,
    pub in_branches: &'static str,
    pub in_no_branch: &'static str,
    pub files_changed: &'static str,
    pub copy_hash: &'static str,

    pub just_now: &'static str,
    pub minutes_ago: &'static str,
    pub hours_ago: &'static str,
    pub yesterday: &'static str,
    pub date_this_year: &'static str,
    pub date_other_year: &'static str,
}

pub static ZH_CN: Strings = Strings {
    app_name: "Paralog",
    repository_count: "{count} 个仓库",
    tab_log: "日志",
    loading: "加载中...",
    loading_history: "正在读取 {count} 个提交...",
    no_commits: "暂无提交",
    no_commits_detail: "提交以后，历史会显示在这里",
    no_matching_commits: "没有符合筛选条件的提交",
    load_failed: "读取历史失败",

    filter_text_placeholder: "文本或哈希",
    filter_branch: "分支",
    filter_user: "用户",
    filter_date: "日期",
    filter_path: "路径",
    regex_tooltip: "正则表达式",
    match_case_tooltip: "区分大小写",
    refresh: "刷新",
    filtering: "筛选中...",
    filter_failed: "筛选失败",
    clear_filter: "清除筛选",
    no_search_results: "没有搜索到结果",
    search_branches: "搜索分支或标签...",
    search_users: "搜索用户...",
    search_paths: "搜索文件或文件夹...",
    me: "我",
    commit_count: "{count} 个提交",
    date_any: "任意时间",
    date_day: "最近 24 小时",
    date_week: "最近 7 天",
    date_month: "最近 30 天",
    date_year: "最近 1 年",
    filter_value: "{name}：{value}",
    view_options: "显示选项",
    sort_by_branch: "按分支排序",
    sort_by_date: "按时间排序",
    show_long_edges: "显示长连线",

    branches_placeholder: "分支或标签",
    head_current: "HEAD（当前分支）",
    local: "本地",
    remote: "远程",
    tags: "标签",
    ahead_tooltip: "有 {count} 个提交还没推送",
    behind_tooltip: "远程有 {count} 个新提交",

    select_commit: "选择一个提交查看详情",
    commits_selected: "已选择 {count} 个提交",
    details_by: "{name}，{date}",
    details_committed_by: "由 {name} 提交于 {date}",
    in_branches: "在 {count} 个分支中：{names}",
    in_no_branch: "不在任何分支中",
    files_changed: "{count} 个文件",
    copy_hash: "复制哈希",

    just_now: "刚刚",
    minutes_ago: "{count} 分钟前",
    hours_ago: "{count} 小时前",
    yesterday: "昨天 {time}",
    date_this_year: "{month}月{day}日 {time}",
    date_other_year: "{year}年{month}月{day}日 {time}",
};

pub static EN: Strings = Strings {
    app_name: "Paralog",
    repository_count: "{count} repositories",
    tab_log: "Log",
    loading: "Loading...",
    loading_history: "Reading {count} commits...",
    no_commits: "No commits yet",
    no_commits_detail: "Commits show up here once you make them",
    no_matching_commits: "No commits match the filters",
    load_failed: "Couldn't read the history",

    filter_text_placeholder: "Text or hash",
    filter_branch: "Branch",
    filter_user: "User",
    filter_date: "Date",
    filter_path: "Paths",
    regex_tooltip: "Regex",
    match_case_tooltip: "Match case",
    refresh: "Refresh",
    filtering: "Filtering...",
    filter_failed: "Couldn't filter",
    clear_filter: "Clear filter",
    no_search_results: "No results",
    search_branches: "Search branches or tags...",
    search_users: "Search users...",
    search_paths: "Search files or folders...",
    me: "Me",
    commit_count: "{count} commits",
    date_any: "Any time",
    date_day: "Last 24 hours",
    date_week: "Last 7 days",
    date_month: "Last 30 days",
    date_year: "Last year",
    filter_value: "{name}: {value}",
    view_options: "View options",
    sort_by_branch: "Sort by branch",
    sort_by_date: "Sort by date",
    show_long_edges: "Show long edges",

    branches_placeholder: "Branches or tags",
    head_current: "HEAD (current branch)",
    local: "Local",
    remote: "Remote",
    tags: "Tags",
    ahead_tooltip: "{count} commits to push",
    behind_tooltip: "{count} new commits on the remote",

    select_commit: "Select a commit to see its details",
    commits_selected: "{count} commits selected",
    details_by: "{name}, {date}",
    details_committed_by: "Committed by {name} on {date}",
    in_branches: "In {count} branches: {names}",
    in_no_branch: "Not in any branch",
    files_changed: "{count} files",
    copy_hash: "Copy hash",

    just_now: "Just now",
    minutes_ago: "{count} min ago",
    hours_ago: "{count} h ago",
    yesterday: "Yesterday {time}",
    date_this_year: "{month_name} {day}, {time}",
    date_other_year: "{month_name} {day}, {year}, {time}",
};
