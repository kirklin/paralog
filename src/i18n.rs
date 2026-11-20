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

/// Replaces each `{name}` in `pattern` with its value. A pattern written `one|many` takes its
/// first form when `count` is 1 and its second otherwise, for languages with plurals.
pub fn fill(pattern: &str, values: &[(&str, &dyn std::fmt::Display)]) -> String {
    let chosen = match pattern.split_once('|') {
        Some((one, many)) => {
            let count = values
                .iter()
                .find(|(name, _)| *name == "count")
                .map(|(_, value)| value.to_string())
                .unwrap_or_else(|| panic!("the pattern {pattern:?} has plurals but no count"));
            if count == "1" { one } else { many }
        }
        None => pattern,
    };
    let mut text = chosen.to_owned();
    for (name, value) in values {
        text = text.replace(&format!("{{{name}}}"), &value.to_string());
    }
    assert!(
        !text.contains('{'),
        "the pattern {pattern:?} names a value that was not given"
    );
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plural_patterns_follow_the_count() {
        assert_eq!(fill(EN.files_changed, &[("count", &1)]), "1 file");
        assert_eq!(fill(EN.files_changed, &[("count", &3)]), "3 files");
        assert_eq!(fill(ZH_CN.files_changed, &[("count", &1)]), "1 个文件");
        assert_eq!(
            fill(EN.in_branches, &[("count", &1), ("names", &"main")]),
            "In 1 branch: main"
        );
    }

    #[test]
    fn chinese_strings_have_no_plural_forms() {
        for pattern in [
            ZH_CN.files_changed,
            ZH_CN.committed,
            ZH_CN.rollback_detail,
            ZH_CN.in_branches,
        ] {
            assert!(!pattern.contains('|'));
        }
    }
}

pub struct Strings {
    pub app_name: &'static str,
    pub repository_count: &'static str,
    pub tab_log: &'static str,
    pub tab_console: &'static str,
    pub console_empty: &'static str,
    pub clear_console: &'static str,
    pub scroll_to_end: &'static str,
    pub operations_waiting: &'static str,
    pub command_failed: &'static str,
    pub operation_running: &'static str,
    pub operation_failed: &'static str,
    pub show_details: &'static str,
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
    pub toggle_branches: &'static str,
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

    pub unchanged_lines: &'static str,
    pub differences_count: &'static str,
    pub no_differences: &'static str,
    pub file_position: &'static str,
    pub previous_difference: &'static str,
    pub next_difference: &'static str,
    pub previous_file: &'static str,
    pub next_file: &'static str,
    pub side_by_side: &'static str,
    pub unified_view: &'static str,
    pub whitespace_exact: &'static str,
    pub whitespace_trim: &'static str,
    pub whitespace_ignore: &'static str,
    pub whitespace_ignore_lines: &'static str,
    pub collapse_unchanged: &'static str,
    pub highlight_words: &'static str,
    pub binary_file: &'static str,
    pub select_file: &'static str,
    pub working_tree: &'static str,
    pub no_file: &'static str,

    pub commit_panel: &'static str,
    pub toggle_commit_panel: &'static str,
    pub changes_group: &'static str,
    pub unversioned_group: &'static str,
    pub ignored_group: &'static str,
    pub reading_changes: &'static str,
    pub no_changes: &'static str,
    pub no_changes_detail: &'static str,
    pub moved_from: &'static str,
    pub merging_notice: &'static str,
    pub commit_message_placeholder: &'static str,
    pub amend: &'static str,
    pub commit: &'static str,
    pub commit_options: &'static str,
    pub author: &'static str,
    pub author_placeholder: &'static str,
    pub sign_off: &'static str,
    pub run_hooks: &'static str,
    pub recent_messages: &'static str,
    pub no_recent_messages: &'static str,
    pub empty_message_error: &'static str,
    pub nothing_selected_error: &'static str,
    pub conflict_error: &'static str,
    pub committed: &'static str,
    pub amended: &'static str,
    pub rollback: &'static str,
    pub rollback_title: &'static str,
    pub rollback_detail: &'static str,
    pub delete_added_files: &'static str,
    pub rolled_back: &'static str,
    pub cancel: &'static str,
    pub show_diff: &'static str,
    pub expand_all: &'static str,
    pub collapse_all: &'static str,
    pub group_by_directory: &'static str,
    pub group_by_repository: &'static str,
    pub show_ignored: &'static str,
    pub add_to_git: &'static str,
    pub added_to_git: &'static str,
    pub delete_files: &'static str,
    pub moved_to_trash: &'static str,
    pub add_to_gitignore: &'static str,
    pub added_to_gitignore: &'static str,
    pub reveal_in_finder: &'static str,
    pub copy_path: &'static str,
    pub open_file: &'static str,
    pub include_change: &'static str,
    pub revert_change: &'static str,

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
    tab_console: "控制台",
    console_empty: "执行过的 Git 命令和输出会显示在这里",
    clear_console: "清空",
    scroll_to_end: "滚动到末尾",
    operations_waiting: "另有 {count} 个等待",
    command_failed: "命令失败，退出码 {code}，用时 {seconds} 秒",
    operation_running: "正在{title}...",
    operation_failed: "{title}失败",
    show_details: "查看详情",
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
    toggle_branches: "显示或隐藏分支",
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

    unchanged_lines: "{count} 行未改动",
    differences_count: "{count} 个差异",
    no_differences: "内容相同",
    file_position: "{index}/{count} 个文件",
    previous_difference: "上一个差异",
    next_difference: "下一个差异",
    previous_file: "上一个文件",
    next_file: "下一个文件",
    side_by_side: "并排查看",
    unified_view: "合并查看",
    whitespace_exact: "不忽略空白",
    whitespace_trim: "忽略首尾空白",
    whitespace_ignore: "忽略所有空白",
    whitespace_ignore_lines: "忽略空白和空行",
    collapse_unchanged: "折叠未改动的部分",
    highlight_words: "标出改动的字词",
    binary_file: "二进制文件无法逐行比较，大小从 {old} 字节变为 {new} 字节",
    select_file: "选择一个文件查看改动",
    working_tree: "当前版本",
    no_file: "不存在",

    commit_panel: "提交",
    toggle_commit_panel: "显示或隐藏提交面板",
    changes_group: "更改",
    unversioned_group: "未纳入版本管理的文件",
    ignored_group: "已忽略的文件",
    reading_changes: "正在读取更改...",
    no_changes: "没有更改",
    no_changes_detail: "修改文件后，更改会显示在这里",
    moved_from: "从 {path} 移动",
    merging_notice: "正在合并，提交会包含全部更改",
    commit_message_placeholder: "提交消息",
    amend: "修正上次提交",
    commit: "提交",
    commit_options: "提交选项",
    author: "作者",
    author_placeholder: "姓名 <邮箱>",
    sign_off: "添加 Signed-off-by",
    run_hooks: "运行 Git 钩子",
    recent_messages: "最近的提交消息",
    no_recent_messages: "暂无最近的提交消息",
    empty_message_error: "请输入提交消息",
    nothing_selected_error: "请选择要提交的更改",
    conflict_error: "{path} 的冲突还没有解决",
    committed: "已提交 {count} 个文件",
    amended: "已修正上次提交",
    rollback: "回滚",
    rollback_title: "回滚更改",
    rollback_detail: "{count} 个文件会恢复为 HEAD 中的版本，未提交的修改会丢失",
    delete_added_files: "删除本地新增的文件",
    rolled_back: "已回滚 {count} 个文件",
    cancel: "取消",
    show_diff: "显示差异",
    expand_all: "全部展开",
    collapse_all: "全部折叠",
    group_by_directory: "按目录分组",
    group_by_repository: "按仓库分组",
    show_ignored: "显示已忽略的文件",
    add_to_git: "添加到 Git",
    added_to_git: "已添加 {count} 个文件到 Git",
    delete_files: "删除",
    moved_to_trash: "已将 {count} 个文件移到废纸篓",
    add_to_gitignore: "添加到 .gitignore",
    added_to_gitignore: "已添加到 .gitignore",
    reveal_in_finder: if cfg!(target_os = "macos") {
        "在访达中显示"
    } else {
        "在文件管理器中显示"
    },
    copy_path: "复制路径",
    open_file: "打开",
    include_change: "提交此更改",
    revert_change: "回滚此更改",

    just_now: "刚刚",
    minutes_ago: "{count} 分钟前",
    hours_ago: "{count} 小时前",
    yesterday: "昨天 {time}",
    date_this_year: "{month}月{day}日 {time}",
    date_other_year: "{year}年{month}月{day}日 {time}",
};

pub static EN: Strings = Strings {
    app_name: "Paralog",
    repository_count: "{count} repository|{count} repositories",
    tab_log: "Log",
    tab_console: "Console",
    console_empty: "Git commands that run and their output show up here",
    clear_console: "Clear",
    scroll_to_end: "Scroll to end",
    operations_waiting: "{count} more waiting",
    command_failed: "Command failed with exit code {code} after {seconds} s",
    operation_running: "{title}...",
    operation_failed: "{title} failed",
    show_details: "Show details",
    loading: "Loading...",
    loading_history: "Reading {count} commit...|Reading {count} commits...",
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
    commit_count: "{count} commit|{count} commits",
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
    toggle_branches: "Show or hide branches",
    head_current: "HEAD (current branch)",
    local: "Local",
    remote: "Remote",
    tags: "Tags",
    ahead_tooltip: "{count} commit to push|{count} commits to push",
    behind_tooltip: "{count} new commit on the remote|{count} new commits on the remote",

    select_commit: "Select a commit to see its details",
    commits_selected: "{count} commit selected|{count} commits selected",
    details_by: "{name}, {date}",
    details_committed_by: "Committed by {name} on {date}",
    in_branches: "In {count} branch: {names}|In {count} branches: {names}",
    in_no_branch: "Not in any branch",
    files_changed: "{count} file|{count} files",
    copy_hash: "Copy hash",

    unchanged_lines: "{count} unchanged line|{count} unchanged lines",
    differences_count: "{count} difference|{count} differences",
    no_differences: "Contents are identical",
    file_position: "{index}/{count} files",
    previous_difference: "Previous difference",
    next_difference: "Next difference",
    previous_file: "Previous file",
    next_file: "Next file",
    side_by_side: "Side by side",
    unified_view: "Unified",
    whitespace_exact: "Don't ignore whitespace",
    whitespace_trim: "Ignore leading and trailing whitespace",
    whitespace_ignore: "Ignore all whitespace",
    whitespace_ignore_lines: "Ignore whitespace and empty lines",
    collapse_unchanged: "Collapse unchanged fragments",
    highlight_words: "Highlight changed words",
    binary_file: "Binary files can't be compared line by line; size changed from {old} to {new} bytes",
    select_file: "Select a file to see its changes",
    working_tree: "Working tree",
    no_file: "Missing",

    commit_panel: "Commit",
    toggle_commit_panel: "Show or hide the commit panel",
    changes_group: "Changes",
    unversioned_group: "Unversioned Files",
    ignored_group: "Ignored Files",
    reading_changes: "Reading changes...",
    no_changes: "No changes",
    no_changes_detail: "Changes show up here once you edit files",
    moved_from: "moved from {path}",
    merging_notice: "Merging: the commit takes every change",
    commit_message_placeholder: "Commit message",
    amend: "Amend",
    commit: "Commit",
    commit_options: "Commit options",
    author: "Author",
    author_placeholder: "Name <email>",
    sign_off: "Add Signed-off-by",
    run_hooks: "Run Git hooks",
    recent_messages: "Recent messages",
    no_recent_messages: "No recent messages",
    empty_message_error: "Enter a commit message",
    nothing_selected_error: "Select the changes to commit",
    conflict_error: "{path} still has conflicts",
    committed: "Committed {count} file|Committed {count} files",
    amended: "Amended the last commit",
    rollback: "Rollback",
    rollback_title: "Roll back changes",
    rollback_detail: "{count} file goes back to its version in HEAD, and uncommitted edits are lost|{count} files go back to their version in HEAD, and uncommitted edits are lost",
    delete_added_files: "Delete local copies of added files",
    rolled_back: "Rolled back {count} file|Rolled back {count} files",
    cancel: "Cancel",
    show_diff: "Show diff",
    expand_all: "Expand all",
    collapse_all: "Collapse all",
    group_by_directory: "Group by directory",
    group_by_repository: "Group by repository",
    show_ignored: "Show ignored files",
    add_to_git: "Add to Git",
    added_to_git: "Added {count} file to Git|Added {count} files to Git",
    delete_files: "Delete",
    moved_to_trash: "Moved {count} file to the Trash|Moved {count} files to the Trash",
    add_to_gitignore: "Add to .gitignore",
    added_to_gitignore: "Added to .gitignore",
    reveal_in_finder: if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else {
        "Show in file manager"
    },
    copy_path: "Copy path",
    open_file: "Open",
    include_change: "Commit this change",
    revert_change: "Revert this change",

    just_now: "Just now",
    minutes_ago: "{count} min ago",
    hours_ago: "{count} h ago",
    yesterday: "Yesterday {time}",
    date_this_year: "{month_name} {day}, {time}",
    date_other_year: "{month_name} {day}, {year}, {time}",
};
