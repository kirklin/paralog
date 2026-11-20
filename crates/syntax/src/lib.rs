use std::sync::OnceLock;

use tree_sitter::{Language as Grammar, Parser};
use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter};

/// What a piece of source code is, for coloring it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Highlight {
    Comment,
    String,
    Escape,
    Regexp,
    Number,
    Constant,
    Keyword,
    Function,
    Type,
    VariableBuiltin,
    Parameter,
    Property,
    Namespace,
    Operator,
    Punctuation,
    Tag,
    Attribute,
    Heading,
    Emphasis,
    Link,
}

/// Capture names the highlight queries use, each with what it stands for. The longest name
/// that prefixes a capture wins.
const CAPTURES: &[(&str, Option<Highlight>)] = &[
    ("attribute", Some(Highlight::Attribute)),
    ("boolean", Some(Highlight::Number)),
    ("character", Some(Highlight::String)),
    ("comment", Some(Highlight::Comment)),
    ("constant", Some(Highlight::Constant)),
    ("constant.builtin", Some(Highlight::Number)),
    ("constructor", Some(Highlight::Type)),
    ("embedded", None),
    ("escape", Some(Highlight::Escape)),
    ("function", Some(Highlight::Function)),
    ("function.builtin", Some(Highlight::Function)),
    ("function.macro", Some(Highlight::Function)),
    ("function.method", Some(Highlight::Function)),
    ("keyword", Some(Highlight::Keyword)),
    ("label", Some(Highlight::Namespace)),
    ("markup.bold", Some(Highlight::Emphasis)),
    ("markup.heading", Some(Highlight::Heading)),
    ("markup.italic", Some(Highlight::Emphasis)),
    ("markup.link", Some(Highlight::Link)),
    ("markup.raw", Some(Highlight::String)),
    ("module", Some(Highlight::Namespace)),
    ("namespace", Some(Highlight::Namespace)),
    ("number", Some(Highlight::Number)),
    ("operator", Some(Highlight::Operator)),
    ("property", Some(Highlight::Property)),
    ("punctuation", Some(Highlight::Punctuation)),
    ("punctuation.special", Some(Highlight::Operator)),
    ("string", Some(Highlight::String)),
    ("string.escape", Some(Highlight::Escape)),
    ("string.regexp", Some(Highlight::Regexp)),
    ("string.special", Some(Highlight::Constant)),
    ("tag", Some(Highlight::Tag)),
    ("text.emphasis", Some(Highlight::Emphasis)),
    ("text.literal", Some(Highlight::String)),
    ("text.reference", Some(Highlight::Link)),
    ("text.strong", Some(Highlight::Emphasis)),
    ("text.title", Some(Highlight::Heading)),
    ("text.uri", Some(Highlight::Link)),
    ("type", Some(Highlight::Type)),
    ("type.builtin", Some(Highlight::Type)),
    ("variable", None),
    ("variable.builtin", Some(Highlight::VariableBuiltin)),
    ("variable.member", Some(Highlight::Property)),
    ("variable.parameter", Some(Highlight::Parameter)),
];

/// A colored piece of one line, in bytes from the start of the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
    pub highlight: Highlight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Language {
    Bash,
    C,
    CSharp,
    Cpp,
    Css,
    Go,
    Html,
    Java,
    JavaScript,
    Json,
    Lua,
    Markdown,
    MarkdownInline,
    Php,
    Python,
    Ruby,
    Rust,
    Swift,
    Toml,
    Tsx,
    TypeScript,
    Yaml,
}

const LANGUAGES: [Language; 22] = [
    Language::Bash,
    Language::C,
    Language::CSharp,
    Language::Cpp,
    Language::Css,
    Language::Go,
    Language::Html,
    Language::Java,
    Language::JavaScript,
    Language::Json,
    Language::Lua,
    Language::Markdown,
    Language::MarkdownInline,
    Language::Php,
    Language::Python,
    Language::Ruby,
    Language::Rust,
    Language::Swift,
    Language::Toml,
    Language::Tsx,
    Language::TypeScript,
    Language::Yaml,
];

impl Language {
    /// The language of a file, by its name.
    pub fn for_path(path: &str) -> Option<Language> {
        let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
        if matches!(
            name.as_str(),
            ".bashrc" | ".zshrc" | ".profile" | "pkgbuild"
        ) {
            return Some(Language::Bash);
        }
        let extension = name.rsplit_once('.').map(|(_, extension)| extension)?;
        Some(match extension {
            "sh" | "bash" | "zsh" => Language::Bash,
            "c" | "h" => Language::C,
            "cs" => Language::CSharp,
            "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => Language::Cpp,
            "css" | "scss" | "less" => Language::Css,
            "go" => Language::Go,
            "html" | "htm" | "vue" | "svelte" => Language::Html,
            "java" => Language::Java,
            "js" | "mjs" | "cjs" | "jsx" => Language::JavaScript,
            "json" | "jsonc" | "json5" => Language::Json,
            "lua" => Language::Lua,
            "md" | "mdx" | "markdown" => Language::Markdown,
            "php" => Language::Php,
            "py" | "pyi" => Language::Python,
            "rb" | "rake" | "gemspec" => Language::Ruby,
            "rs" => Language::Rust,
            "swift" => Language::Swift,
            "toml" => Language::Toml,
            "tsx" => Language::Tsx,
            "ts" | "mts" | "cts" => Language::TypeScript,
            "yaml" | "yml" => Language::Yaml,
            _ => return None,
        })
    }

    /// The language a code block or an embedded section names, such as `rust` or `js`.
    fn for_name(name: &str) -> Option<Language> {
        let name = name.trim().to_ascii_lowercase();
        Some(match name.as_str() {
            "bash" | "sh" | "shell" | "zsh" => Language::Bash,
            "c" => Language::C,
            "c#" | "csharp" | "cs" => Language::CSharp,
            "c++" | "cpp" => Language::Cpp,
            "css" => Language::Css,
            "go" | "golang" => Language::Go,
            "html" => Language::Html,
            "java" => Language::Java,
            "javascript" | "js" | "jsx" => Language::JavaScript,
            "json" => Language::Json,
            "lua" => Language::Lua,
            "markdown" | "md" => Language::Markdown,
            "markdown_inline" => Language::MarkdownInline,
            "php" => Language::Php,
            "python" | "py" => Language::Python,
            "ruby" | "rb" => Language::Ruby,
            "rust" | "rs" => Language::Rust,
            "swift" => Language::Swift,
            "toml" => Language::Toml,
            "tsx" => Language::Tsx,
            "typescript" | "ts" => Language::TypeScript,
            "yaml" | "yml" => Language::Yaml,
            _ => return None,
        })
    }

    fn grammar(self) -> Grammar {
        match self {
            Language::Bash => tree_sitter_bash::LANGUAGE.into(),
            Language::C => tree_sitter_c::LANGUAGE.into(),
            Language::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
            Language::Cpp => tree_sitter_cpp::LANGUAGE.into(),
            Language::Css => tree_sitter_css::LANGUAGE.into(),
            Language::Go => tree_sitter_go::LANGUAGE.into(),
            Language::Html => tree_sitter_html::LANGUAGE.into(),
            Language::Java => tree_sitter_java::LANGUAGE.into(),
            Language::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Language::Json => tree_sitter_json::LANGUAGE.into(),
            Language::Lua => tree_sitter_lua::LANGUAGE.into(),
            Language::Markdown => tree_sitter_md::LANGUAGE.into(),
            Language::MarkdownInline => tree_sitter_md::INLINE_LANGUAGE.into(),
            Language::Php => tree_sitter_php::LANGUAGE_PHP.into(),
            Language::Python => tree_sitter_python::LANGUAGE.into(),
            Language::Ruby => tree_sitter_ruby::LANGUAGE.into(),
            Language::Rust => tree_sitter_rust::LANGUAGE.into(),
            Language::Swift => tree_sitter_swift::LANGUAGE.into(),
            Language::Toml => tree_sitter_toml_ng::LANGUAGE.into(),
            Language::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Language::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Language::Yaml => tree_sitter_yaml::LANGUAGE.into(),
        }
    }

    /// Highlight, injection and locals queries.
    fn queries(self) -> (String, &'static str, &'static str) {
        match self {
            Language::Bash => (tree_sitter_bash::HIGHLIGHT_QUERY.into(), "", ""),
            Language::C => (tree_sitter_c::HIGHLIGHT_QUERY.into(), "", ""),
            Language::CSharp => (tree_sitter_c_sharp::HIGHLIGHTS_QUERY.into(), "", ""),
            Language::Cpp => (
                format!(
                    "{}\n{}",
                    tree_sitter_cpp::HIGHLIGHT_QUERY,
                    tree_sitter_c::HIGHLIGHT_QUERY
                ),
                "",
                "",
            ),
            Language::Css => (tree_sitter_css::HIGHLIGHTS_QUERY.into(), "", ""),
            Language::Go => (tree_sitter_go::HIGHLIGHTS_QUERY.into(), "", ""),
            Language::Html => (
                tree_sitter_html::HIGHLIGHTS_QUERY.into(),
                tree_sitter_html::INJECTIONS_QUERY,
                "",
            ),
            Language::Java => (tree_sitter_java::HIGHLIGHTS_QUERY.into(), "", ""),
            Language::JavaScript => (
                format!(
                    "{}\n{}",
                    tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
                    tree_sitter_javascript::HIGHLIGHT_QUERY
                ),
                tree_sitter_javascript::INJECTIONS_QUERY,
                tree_sitter_javascript::LOCALS_QUERY,
            ),
            Language::Json => (tree_sitter_json::HIGHLIGHTS_QUERY.into(), "", ""),
            Language::Lua => (
                tree_sitter_lua::HIGHLIGHTS_QUERY.into(),
                "",
                tree_sitter_lua::LOCALS_QUERY,
            ),
            Language::Markdown => (
                tree_sitter_md::HIGHLIGHT_QUERY_BLOCK.into(),
                tree_sitter_md::INJECTION_QUERY_BLOCK,
                "",
            ),
            Language::MarkdownInline => (
                tree_sitter_md::HIGHLIGHT_QUERY_INLINE.into(),
                tree_sitter_md::INJECTION_QUERY_INLINE,
                "",
            ),
            Language::Php => (
                tree_sitter_php::HIGHLIGHTS_QUERY.into(),
                tree_sitter_php::INJECTIONS_QUERY,
                "",
            ),
            Language::Python => (tree_sitter_python::HIGHLIGHTS_QUERY.into(), "", ""),
            Language::Ruby => (
                tree_sitter_ruby::HIGHLIGHTS_QUERY.into(),
                "",
                tree_sitter_ruby::LOCALS_QUERY,
            ),
            Language::Rust => (
                tree_sitter_rust::HIGHLIGHTS_QUERY.into(),
                tree_sitter_rust::INJECTIONS_QUERY,
                "",
            ),
            Language::Swift => (
                tree_sitter_swift::HIGHLIGHTS_QUERY.into(),
                "",
                tree_sitter_swift::LOCALS_QUERY,
            ),
            Language::Toml => (tree_sitter_toml_ng::HIGHLIGHTS_QUERY.into(), "", ""),
            Language::Tsx => (
                format!(
                    "{}\n{}\n{}",
                    tree_sitter_typescript::HIGHLIGHTS_QUERY,
                    tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
                    tree_sitter_javascript::HIGHLIGHT_QUERY
                ),
                "",
                tree_sitter_typescript::LOCALS_QUERY,
            ),
            Language::TypeScript => (
                format!(
                    "{}\n{}",
                    tree_sitter_typescript::HIGHLIGHTS_QUERY,
                    tree_sitter_javascript::HIGHLIGHT_QUERY
                ),
                "",
                tree_sitter_typescript::LOCALS_QUERY,
            ),
            Language::Yaml => (tree_sitter_yaml::HIGHLIGHTS_QUERY.into(), "", ""),
        }
    }

    /// Node kinds that open a definition worth naming above folded code.
    fn definitions(self) -> &'static [&'static str] {
        match self {
            Language::Rust => &[
                "function_item",
                "impl_item",
                "struct_item",
                "enum_item",
                "trait_item",
                "mod_item",
                "macro_definition",
            ],
            Language::Go => &[
                "function_declaration",
                "method_declaration",
                "type_declaration",
            ],
            Language::JavaScript | Language::TypeScript | Language::Tsx => &[
                "function_declaration",
                "generator_function_declaration",
                "method_definition",
                "class_declaration",
                "abstract_class_declaration",
                "interface_declaration",
                "enum_declaration",
                "internal_module",
            ],
            Language::Python => &["function_definition", "class_definition"],
            Language::Java => &[
                "method_declaration",
                "constructor_declaration",
                "class_declaration",
                "interface_declaration",
                "enum_declaration",
            ],
            Language::C => &["function_definition", "struct_specifier"],
            Language::Cpp => &[
                "function_definition",
                "class_specifier",
                "struct_specifier",
                "namespace_definition",
            ],
            Language::CSharp => &[
                "method_declaration",
                "constructor_declaration",
                "class_declaration",
                "interface_declaration",
                "namespace_declaration",
            ],
            Language::Php => &[
                "function_definition",
                "method_declaration",
                "class_declaration",
            ],
            Language::Ruby => &["method", "singleton_method", "class", "module"],
            Language::Swift => &[
                "function_declaration",
                "class_declaration",
                "protocol_declaration",
            ],
            Language::Lua => &["function_declaration"],
            Language::Bash => &["function_definition"],
            Language::Css => &["rule_set", "media_statement"],
            Language::Toml => &["table", "table_array_element"],
            Language::Markdown => &["section"],
            Language::Html | Language::Json | Language::Yaml | Language::MarkdownInline => &[],
        }
    }

    fn configuration(self) -> &'static HighlightConfiguration {
        static CONFIGURATIONS: [OnceLock<HighlightConfiguration>; 22] =
            [const { OnceLock::new() }; 22];
        let index = LANGUAGES
            .iter()
            .position(|language| *language == self)
            .expect("every language is listed");
        CONFIGURATIONS[index].get_or_init(|| {
            let (highlights, injections, locals) = self.queries();
            let mut configuration = HighlightConfiguration::new(
                self.grammar(),
                format!("{self:?}"),
                &highlights,
                injections,
                locals,
            )
            .unwrap_or_else(|error| panic!("the {self:?} highlight queries compile: {error}"));
            let names: Vec<&str> = CAPTURES.iter().map(|(name, _)| *name).collect();
            configuration.configure(&names);
            configuration
        })
    }
}

/// Splits `source` into lines the way Git counts them: at `\n`, dropping a `\r` before it,
/// with no extra line after a final line break. Returns the byte range of each line.
pub fn line_ranges(source: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    for (index, byte) in source.bytes().enumerate() {
        if byte == b'\n' {
            let end = if index > start && source.as_bytes()[index - 1] == b'\r' {
                index - 1
            } else {
                index
            };
            ranges.push(start..end);
            start = index + 1;
        }
    }
    if start < source.len() {
        ranges.push(start..source.len());
    }
    ranges
}

/// The colored pieces of every line of `source`.
pub fn highlight_lines(language: Language, source: &str) -> Vec<Vec<Span>> {
    let lines = line_ranges(source);
    let mut result: Vec<Vec<Span>> = vec![Vec::new(); lines.len()];
    let mut highlighter = Highlighter::new();
    let Ok(events) = highlighter.highlight(
        language.configuration(),
        source.as_bytes(),
        None,
        None,
        |name| Language::for_name(name).map(Language::configuration),
    ) else {
        return result;
    };
    let mut stack: Vec<Option<Highlight>> = Vec::new();
    let mut line = 0usize;
    for event in events {
        let Ok(event) = event else {
            break;
        };
        match event {
            HighlightEvent::HighlightStart(highlight) => stack.push(CAPTURES[highlight.0].1),
            HighlightEvent::HighlightEnd => {
                stack.pop();
            }
            HighlightEvent::Source { start, end } => {
                let Some(highlight) = stack.iter().rev().find_map(|highlight| *highlight) else {
                    continue;
                };
                while line < lines.len() && lines[line].end < start {
                    line += 1;
                }
                let mut current = line;
                while current < lines.len() && lines[current].start < end {
                    let range = &lines[current];
                    let from = start.max(range.start);
                    let to = end.min(range.end);
                    if from < to {
                        result[current].push(Span {
                            start: (from - range.start) as u32,
                            end: (to - range.start) as u32,
                            highlight,
                        });
                    }
                    current += 1;
                }
            }
        }
    }
    result
}

/// For every line of `source`, the line that opens the innermost definition around it, such
/// as the signature of the function the line is in. A line that opens a definition belongs to
/// the one around it.
pub fn definition_headers(language: Language, source: &str) -> Vec<Option<u32>> {
    let lines = line_ranges(source);
    let mut headers = vec![None; lines.len()];
    let kinds = language.definitions();
    if kinds.is_empty() {
        return headers;
    }
    let mut parser = Parser::new();
    parser
        .set_language(&language.grammar())
        .expect("the bundled grammars match the parser");
    let Some(tree) = parser.parse(source, None) else {
        return headers;
    };
    let mut definitions: Vec<(usize, usize)> = Vec::new();
    let mut cursor = tree.walk();
    'walk: loop {
        let node = cursor.node();
        if kinds.contains(&node.kind()) {
            definitions.push((node.start_position().row, node.end_position().row));
        }
        if cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                continue 'walk;
            }
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    // Outer definitions first, so inner ones overwrite the lines they cover.
    definitions.sort_by_key(|(start, end)| (*start, std::cmp::Reverse(*end)));
    for (start, end) in definitions {
        for header in headers
            .iter_mut()
            .take(end.min(lines.len().saturating_sub(1)) + 1)
            .skip(start + 1)
        {
            *header = Some(start as u32);
        }
    }
    headers
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of<'a>(source: &'a str, line: usize, span: &Span) -> &'a str {
        let range = &line_ranges(source)[line];
        &source[range.start + span.start as usize..range.start + span.end as usize]
    }

    #[test]
    fn every_language_compiles_its_queries() {
        for language in LANGUAGES {
            language.configuration();
        }
    }

    #[test]
    fn colors_rust_keywords_strings_and_comments() {
        let source = "// greet\nfn main() {\n    let name = \"Kirk\";\n}\n";
        let lines = highlight_lines(Language::Rust, source);
        assert_eq!(lines.len(), 4);
        assert!(
            lines[0]
                .iter()
                .any(|span| span.highlight == Highlight::Comment)
        );
        let keywords: Vec<&str> = lines[1]
            .iter()
            .filter(|span| span.highlight == Highlight::Keyword)
            .map(|span| text_of(source, 1, span))
            .collect();
        assert_eq!(keywords, ["fn"]);
        let strings: Vec<&str> = lines[2]
            .iter()
            .filter(|span| span.highlight == Highlight::String)
            .map(|span| text_of(source, 2, span))
            .collect();
        assert_eq!(strings.concat(), "\"Kirk\"");
    }

    #[test]
    fn colors_typescript_and_code_inside_markdown() {
        let ts = highlight_lines(Language::TypeScript, "const value: number = 1;\n");
        assert!(
            ts[0]
                .iter()
                .any(|span| span.highlight == Highlight::Keyword)
        );
        assert!(ts[0].iter().any(|span| span.highlight == Highlight::Type));
        let source = "# Title\n\n```rust\nfn main() {}\n```\n";
        let md = highlight_lines(Language::Markdown, source);
        assert!(
            md[0]
                .iter()
                .any(|span| span.highlight == Highlight::Heading)
        );
        assert!(
            md[3]
                .iter()
                .any(|span| span.highlight == Highlight::Keyword)
        );
    }

    #[test]
    fn finds_the_definition_around_each_line() {
        let source = "package main\n\nfunc (e *Env) Start(t int) {\n\tx := 1\n\ty := 2\n}\n\nfunc other() {}\n";
        let headers = definition_headers(Language::Go, source);
        assert_eq!(headers[3], Some(2));
        assert_eq!(headers[4], Some(2));
        assert_eq!(headers[2], None);
        assert_eq!(headers[7], None);
    }

    #[test]
    fn splits_lines_without_their_line_endings() {
        assert_eq!(line_ranges("a\r\nbc\n"), vec![0..1, 3..5]);
        assert_eq!(line_ranges("a\n\nb"), vec![0..1, 2..2, 3..4]);
        assert!(line_ranges("").is_empty());
        assert_eq!(line_ranges("x"), vec![0..1]);
    }

    #[test]
    fn knows_languages_by_file_name() {
        assert_eq!(Language::for_path("src/app/page.tsx"), Some(Language::Tsx));
        assert_eq!(Language::for_path("Cargo.toml"), Some(Language::Toml));
        assert_eq!(Language::for_path("README"), None);
    }
}
