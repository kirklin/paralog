use gpui::Hsla;
use ui::{IconName, Theme};
use vcs::changes::ChangeKind;

/// The icon for a file, by what kind of file its name suggests.
pub fn icon_for(path: &str) -> IconName {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    if matches!(name.as_str(), "dockerfile" | "makefile" | "justfile") {
        return IconName::FileTerminal;
    }
    if name.ends_with(".lock") || name == "package-lock.json" || name == "pnpm-lock.yaml" {
        return IconName::FileLock;
    }
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .unwrap_or("");
    match extension {
        "rs" | "go" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "py" | "java" | "kt"
        | "kts" | "swift" | "c" | "h" | "cc" | "cpp" | "hpp" | "cs" | "rb" | "php" | "lua"
        | "vue" | "svelte" | "scala" | "dart" | "zig" | "sql" | "css" | "scss" | "less"
        | "html" | "xml" | "proto" => IconName::FileCode,
        "json" | "jsonc" | "json5" => IconName::FileJson,
        "md" | "mdx" | "txt" | "rst" | "adoc" | "tex" => IconName::FileText,
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" | "bmp" | "avif" | "heic" => {
            IconName::FileImage
        }
        "toml" | "yaml" | "yml" | "ini" | "cfg" | "conf" | "env" | "properties"
        | "editorconfig" => IconName::FileCog,
        "sh" | "bash" | "zsh" | "fish" | "ps1" | "bat" => IconName::FileTerminal,
        "zip" | "tar" | "gz" | "tgz" | "xz" | "7z" | "rar" | "jar" => IconName::FileArchive,
        "csv" | "tsv" | "xlsx" | "xls" => IconName::FileSpreadsheet,
        "mp4" | "mov" | "webm" | "mkv" => IconName::FileVideo,
        "mp3" | "wav" | "flac" | "m4a" | "ogg" => IconName::FileAudio,
        "ttf" | "otf" | "woff" | "woff2" => IconName::FileType,
        "pdf" => IconName::FileText,
        _ => IconName::File,
    }
}

/// The color a file's name takes for how it changed.
pub fn change_color(kind: ChangeKind, theme: &Theme) -> Hsla {
    match kind {
        ChangeKind::Added => theme.git_added,
        ChangeKind::Modified => theme.git_modified,
        ChangeKind::Deleted => theme.git_deleted,
        ChangeKind::Renamed | ChangeKind::Copied => theme.git_renamed,
    }
}
