use std::sync::{Arc, LazyLock};

use gpui::{Hsla, Image, ImageFormat, IntoElement, Pixels, img, prelude::*};
use ui::{Appearance, Theme};
use vcs::changes::ChangeKind;

/// Declares the kinds of files with a mark of their own, each drawn once for a light and once
/// for a dark appearance in `assets/file-icons`.
macro_rules! kinds {
    ($($kind:ident = $file:literal,)*) => {
        /// The kinds of files with a mark of their own: languages, formats and the files that
        /// common tools read.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum FileKind {
            $($kind,)*
        }

        impl FileKind {
            const ALL: &[FileKind] = &[$(FileKind::$kind,)*];

            /// The drawing of the mark for `appearance`.
            fn drawing(self, appearance: Appearance) -> &'static [u8] {
                match appearance {
                    Appearance::Light => match self {
                        $(FileKind::$kind => include_bytes!(
                            concat!("../assets/file-icons/light/", $file, ".svg")
                        ),)*
                    },
                    Appearance::Dark => match self {
                        $(FileKind::$kind => include_bytes!(
                            concat!("../assets/file-icons/dark/", $file, ".svg")
                        ),)*
                    },
                }
            }
        }
    };
}

kinds! {
    File = "file",
    C = "c",
    CHeader = "c-header",
    Cpp = "cpp",
    CppHeader = "cpp-header",
    CSharp = "csharp",
    Go = "go",
    GoMod = "go-mod",
    GoTemplate = "go-template",
    Rust = "rust",
    Java = "java",
    JavaJar = "java-jar",
    JavaClass = "java-class",
    Kotlin = "kotlin",
    Scala = "scala",
    Groovy = "groovy",
    Swift = "swift",
    Dart = "dart",
    Python = "python",
    PythonCompiled = "python-compiled",
    Ruby = "ruby",
    Php = "php",
    Perl = "perl",
    Lua = "lua",
    R = "r",
    Julia = "julia",
    Zig = "zig",
    Nim = "nim",
    Crystal = "crystal",
    Elixir = "elixir",
    Erlang = "erlang",
    Haskell = "haskell",
    OCaml = "ocaml",
    FSharp = "fsharp",
    Clojure = "clojure",
    Lisp = "lisp",
    Scheme = "scheme",
    Racket = "racket",
    Elm = "elm",
    Gleam = "gleam",
    V = "v",
    Vala = "vala",
    D = "d",
    Haxe = "haxe",
    Fortran = "fortran",
    Cobol = "cobol",
    Assembly = "assembly",
    Matlab = "matlab",
    Prolog = "prolog",
    Odin = "odin",
    Hare = "hare",
    Solidity = "solidity",
    WebAssembly = "web-assembly",
    Verilog = "verilog",
    Cuda = "cuda",
    Shader = "shader",
    JavaScript = "javascript",
    JavaScriptReact = "javascript-react",
    JavaScriptTest = "javascript-test",
    TypeScript = "typescript",
    TypeScriptReact = "typescript-react",
    TypeScriptDefinitions = "typescript-def",
    TypeScriptTest = "typescript-test",
    Vue = "vue",
    Svelte = "svelte",
    Astro = "astro",
    CoffeeScript = "coffeescript",
    Godot = "godot",
    Nix = "nix",
    Terraform = "terraform",
    Puppet = "puppet",
    PowerShell = "powershell",
    Batch = "batch",
    Shell = "bash",
    Html = "html",
    Css = "css",
    Sass = "sass",
    Less = "less",
    Json = "json",
    Yaml = "yaml",
    Toml = "toml",
    Xml = "xml",
    Markdown = "markdown",
    Mdx = "markdown-mdx",
    AsciiDoc = "asciidoc",
    Org = "org",
    Latex = "latex",
    Typst = "typst",
    Text = "text",
    Csv = "csv",
    Database = "database",
    GraphQl = "graphql",
    Proto = "proto",
    Jupyter = "jupyter",
    Vim = "vim",
    Kdl = "kdl",
    Mermaid = "mermaid",
    PlantUml = "plantuml",
    Haml = "haml",
    Pug = "pug",
    Handlebars = "handlebars",
    Ejs = "ejs",
    Twig = "twig",
    Jinja = "jinja",
    Liquid = "liquid",
    Razor = "razor",
    Xaml = "xaml",
    Http = "http",
    Log = "log",
    Pdf = "pdf",
    Word = "ms-word",
    Excel = "ms-excel",
    PowerPoint = "ms-powerpoint",
    Image = "image",
    Svg = "svg",
    Font = "font",
    Audio = "audio",
    Video = "video",
    Archive = "zip",
    Executable = "exe",
    Binary = "binary",
    Key = "key",
    Certificate = "certificate",
    Docker = "docker",
    DockerCompose = "docker-compose",
    DockerIgnore = "docker-ignore",
    Makefile = "makefile",
    CMake = "cmake",
    Meson = "meson",
    Ninja = "ninja",
    Bazel = "bazel",
    Gradle = "gradle",
    Just = "just",
    Cargo = "cargo",
    CargoLock = "cargo-lock",
    PackageJson = "package-json",
    Npm = "npm",
    NpmLock = "npm-lock",
    Pnpm = "pnpm",
    PnpmLock = "pnpm-lock",
    Yarn = "yarn",
    YarnLock = "yarn-lock",
    Bun = "bun",
    BunLock = "bun-lock",
    Deno = "deno",
    Lock = "lock",
    Git = "git",
    EditorConfig = "editorconfig",
    Env = "env",
    Properties = "properties",
    License = "license",
    Readme = "readme",
    Changelog = "changelog",
    TypeScriptConfig = "typescript-config",
    JavaScriptConfig = "javascript-config",
    Vite = "vite",
    Webpack = "webpack",
    Rollup = "rollup",
    Tailwind = "tailwind",
    UnoCss = "unocss",
    Eslint = "eslint",
    Prettier = "prettier",
    Babel = "babel",
    Vitest = "vitest",
    Jest = "jest",
    Workflow = "workflow",
    GitLab = "gitlab",
    PythonConfig = "python-config",
    PoetryLock = "poetry-lock",
    Uv = "uv",
    RubyGem = "ruby-gem",
    RubyGemLock = "ruby-gem-lock",
    VisualStudio = "visual-studio",
    NuGet = "nuget",
    Xcode = "xcode",
    Android = "android",
    Nginx = "nginx",
    Prisma = "prisma",
    CodeOwners = "codeowners",
    Contributing = "contributing",
    Security = "security",
    Todo = "todo",
    Diff = "diff",
}

impl FileKind {
    /// The mark as an image for `appearance`, read once.
    pub fn image(self, appearance: Appearance) -> Arc<Image> {
        static LIGHT: LazyLock<Vec<Arc<Image>>> = LazyLock::new(|| images(Appearance::Light));
        static DARK: LazyLock<Vec<Arc<Image>>> = LazyLock::new(|| images(Appearance::Dark));
        let images = match appearance {
            Appearance::Light => &LIGHT,
            Appearance::Dark => &DARK,
        };
        images[self as usize].clone()
    }
}

fn images(appearance: Appearance) -> Vec<Arc<Image>> {
    FileKind::ALL
        .iter()
        .map(|kind| {
            Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                kind.drawing(appearance).to_vec(),
            ))
        })
        .collect()
}

/// The mark of the file at `path`, `size` wide, in the colors of `theme`.
pub fn file_icon(path: &str, size: Pixels, theme: &Theme) -> impl IntoElement + use<> {
    img(kind_of(path).image(theme.appearance))
        .flex_none()
        .size(size)
}

/// The kind of file at `path`: by its whole name first, as for `Cargo.toml` or `Dockerfile`,
/// then by its extensions from the longest, so `.d.ts` counts before `.ts`.
pub fn kind_of(path: &str) -> FileKind {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    if let Some(kind) = by_name(&name) {
        return kind;
    }
    let in_workflows = path.contains(".github/workflows/");
    if in_workflows && (name.ends_with(".yml") || name.ends_with(".yaml")) {
        return FileKind::Workflow;
    }
    let mut rest = name.as_str();
    while let Some((_, extension)) = rest.split_once('.') {
        if let Some(kind) = by_extension(extension) {
            return kind;
        }
        rest = extension;
    }
    FileKind::File
}

/// The kind of a file the tools that read it know by its whole name, in lowercase.
fn by_name(name: &str) -> Option<FileKind> {
    use FileKind::*;
    let script = |name: &str| {
        [".js", ".cjs", ".mjs", ".ts", ".cts", ".mts", ".json"]
            .iter()
            .any(|extension| name.ends_with(extension))
    };
    let yaml = name.ends_with(".yml") || name.ends_with(".yaml");
    let kind = match name {
        "dockerfile" | "containerfile" => Docker,
        _ if name.starts_with("dockerfile.") || name.ends_with(".dockerfile") => Docker,
        _ if (name.starts_with("docker-compose") || name.starts_with("compose.")) && yaml => {
            DockerCompose
        }
        ".dockerignore" | ".containerignore" => DockerIgnore,
        "makefile" | "gnumakefile" | "kbuild" => Makefile,
        "cmakelists.txt" | "cmakecache.txt" => CMake,
        "meson.build" | "meson_options.txt" | "meson.options" => Meson,
        "build.bazel" | "workspace" | "workspace.bazel" | "module.bazel" | ".bazelrc"
        | ".bazelversion" => Bazel,
        "build.gradle"
        | "build.gradle.kts"
        | "settings.gradle"
        | "settings.gradle.kts"
        | "gradle.properties"
        | "gradle-wrapper.properties"
        | "gradlew" => Gradle,
        "justfile" | ".justfile" => Just,
        "cargo.toml" => Cargo,
        "cargo.lock" => CargoLock,
        "package.json" | ".nvmrc" | ".node-version" => PackageJson,
        ".npmrc" | ".npmignore" => Npm,
        "package-lock.json" | "npm-shrinkwrap.json" => NpmLock,
        "pnpm-workspace.yaml" | ".pnpmfile.cjs" => Pnpm,
        "pnpm-lock.yaml" => PnpmLock,
        ".yarnrc" | ".yarnrc.yml" | ".yarnrc.yaml" => Yarn,
        "yarn.lock" => YarnLock,
        "bunfig.toml" => Bun,
        "bun.lock" | "bun.lockb" => BunLock,
        "deno.json" | "deno.jsonc" => Deno,
        "go.mod" | "go.sum" | "go.work" | "go.work.sum" => GoMod,
        ".gitignore"
        | ".gitattributes"
        | ".gitmodules"
        | ".gitkeep"
        | ".gitconfig"
        | ".gitmessage"
        | ".git-blame-ignore-revs"
        | ".mailmap"
        | ".keep" => Git,
        ".gitlab-ci.yml" | ".gitlab-ci.yaml" => GitLab,
        ".editorconfig" => EditorConfig,
        ".env" | ".envrc" => Env,
        _ if name.starts_with(".env.") => Env,
        "license" | "licence" | "copying" | "unlicense" | "copyright" => License,
        _ if ["license.", "licence.", "license-", "copying.", "copyright."]
            .iter()
            .any(|start| name.starts_with(start)) =>
        {
            License
        }
        "readme" => Readme,
        _ if name.starts_with("readme.") => Readme,
        "changelog" | "changes" | "changes.md" | "history.md" | "news" | "news.md" => Changelog,
        _ if name.starts_with("changelog.") => Changelog,
        "codeowners" | "owners" => CodeOwners,
        "contributing" => Contributing,
        _ if name.starts_with("contributing.") => Contributing,
        "security" | "security.md" | "security.txt" => Security,
        "todo" | "todo.md" | "todos.md" | "todo.txt" => Todo,
        "jsconfig.json" => JavaScriptConfig,
        _ if name.starts_with("tsconfig") && name.ends_with(".json") => TypeScriptConfig,
        _ if name.starts_with("vite.config.") && script(name) => Vite,
        _ if (name.starts_with("vitest.config.") || name.starts_with("vitest.workspace."))
            && script(name) =>
        {
            Vitest
        }
        _ if name.starts_with("webpack.") && script(name) => Webpack,
        _ if name.starts_with("rollup.config.") && script(name) => Rollup,
        _ if name.starts_with("tailwind.config.") && script(name) => Tailwind,
        _ if (name.starts_with("uno.config.") || name.starts_with("unocss.config."))
            && script(name) =>
        {
            UnoCss
        }
        ".eslintignore" => Eslint,
        _ if name.starts_with(".eslintrc") || name.starts_with("eslint.config.") => Eslint,
        ".prettierignore" => Prettier,
        _ if name.starts_with(".prettierrc") || name.starts_with("prettier.config.") => Prettier,
        _ if name.starts_with(".babelrc") || name.starts_with("babel.config.") => Babel,
        _ if name.starts_with("jest.config.") && script(name) => Jest,
        "pyproject.toml" | "setup.py" | "setup.cfg" | "pipfile" | ".python-version"
        | "requirements.txt" => PythonConfig,
        _ if name.starts_with("requirements") && name.ends_with(".txt") => PythonConfig,
        "poetry.lock" | "pipfile.lock" => PoetryLock,
        "uv.lock" => Uv,
        "gemfile" => RubyGem,
        "gemfile.lock" => RubyGemLock,
        "rakefile" | ".ruby-version" => Ruby,
        "flake.lock" => Nix,
        "androidmanifest.xml" => Android,
        "nginx.conf" => Nginx,
        "nuget.config" => NuGet,
        _ => return None,
    };
    Some(kind)
}

/// The kind of a file by an extension of its name, in lowercase and without the first dot.
fn by_extension(extension: &str) -> Option<FileKind> {
    use FileKind::*;
    let kind = match extension {
        "c" | "i" | "m" => C,
        "h" => CHeader,
        "cc" | "cpp" | "cxx" | "c++" | "cp" | "mm" | "ino" => Cpp,
        "hh" | "hpp" | "hxx" | "h++" | "inl" | "ipp" | "tcc" => CppHeader,
        "cs" | "csx" => CSharp,
        "go" => Go,
        "tmpl" | "gotmpl" | "gohtml" | "templ" => GoTemplate,
        "rs" | "ron" => Rust,
        "java" | "jsp" => Java,
        "jar" | "war" | "ear" => JavaJar,
        "class" => JavaClass,
        "kt" | "kts" => Kotlin,
        "scala" | "sc" | "sbt" => Scala,
        "groovy" | "gvy" | "gy" | "gsh" => Groovy,
        "swift" => Swift,
        "dart" => Dart,
        "py" | "pyw" | "pyi" | "pyx" | "pxd" => Python,
        "pyc" | "pyo" | "pyd" => PythonCompiled,
        "rb" | "erb" | "rbs" | "rake" | "gemspec" | "podspec" | "ru" => Ruby,
        "php" | "phtml" => Php,
        "pl" | "pm" | "pod" | "t" | "psgi" | "raku" | "rakumod" | "p6" | "pl6" | "pm6" => Perl,
        "lua" | "luau" => Lua,
        "r" | "rmd" => R,
        "jl" => Julia,
        "zig" | "zon" => Zig,
        "nim" | "nims" | "nimble" => Nim,
        "cr" | "ecr" => Crystal,
        "ex" | "exs" | "eex" | "leex" | "heex" => Elixir,
        "erl" | "hrl" => Erlang,
        "hs" | "lhs" | "cabal" => Haskell,
        "ml" | "mli" | "mll" | "mly" => OCaml,
        "fs" | "fsx" | "fsi" => FSharp,
        "clj" | "cljs" | "cljc" | "edn" => Clojure,
        "lisp" | "lsp" | "cl" | "el" => Lisp,
        "scm" | "ss" => Scheme,
        "rkt" => Racket,
        "elm" => Elm,
        "gleam" => Gleam,
        "v" => V,
        "vala" | "vapi" => Vala,
        "d" | "di" => D,
        "hx" | "hxml" => Haxe,
        "f" | "for" | "f77" | "f90" | "f95" | "f03" | "f08" => Fortran,
        "cob" | "cbl" | "cpy" => Cobol,
        "asm" | "s" | "nasm" | "a51" => Assembly,
        "mat" | "mlx" => Matlab,
        "pro" => Prolog,
        "odin" => Odin,
        "ha" => Hare,
        "sol" => Solidity,
        "wasm" | "wat" => WebAssembly,
        "sv" | "svh" | "vh" | "vhd" | "vhdl" => Verilog,
        "cu" | "cuh" => Cuda,
        "glsl" | "vert" | "frag" | "geom" | "comp" | "tesc" | "tese" | "hlsl" | "wgsl"
        | "metal" | "shader" => Shader,
        "js" | "cjs" | "mjs" | "es6" => JavaScript,
        "jsx" => JavaScriptReact,
        "spec.js" | "test.js" | "spec.cjs" | "test.cjs" | "spec.mjs" | "test.mjs" | "spec.jsx"
        | "test.jsx" => JavaScriptTest,
        "ts" | "cts" | "mts" => TypeScript,
        "tsx" => TypeScriptReact,
        "d.ts" | "d.cts" | "d.mts" => TypeScriptDefinitions,
        "spec.ts" | "test.ts" | "spec.cts" | "test.cts" | "spec.mts" | "test.mts" | "spec.tsx"
        | "test.tsx" => TypeScriptTest,
        "vue" => Vue,
        "svelte" => Svelte,
        "astro" => Astro,
        "coffee" | "cson" | "litcoffee" => CoffeeScript,
        "gd" | "tscn" | "tres" | "godot" => Godot,
        "nix" => Nix,
        "tf" | "tfvars" | "tfstate" | "hcl" => Terraform,
        "pp" | "epp" => Puppet,
        "ps1" | "psm1" | "psd1" => PowerShell,
        "bat" | "cmd" => Batch,
        "sh" | "bash" | "zsh" | "fish" | "ksh" | "csh" | "tcsh" | "awk" | "command" => Shell,
        "html" | "htm" | "xhtml" => Html,
        "css" => Css,
        "scss" | "sass" => Sass,
        "less" => Less,
        "json" | "jsonc" | "json5" | "jsonl" | "ndjson" | "hjson" | "geojson" | "webmanifest"
        | "tsbuildinfo" => Json,
        "yml" | "yaml" => Yaml,
        "toml" => Toml,
        "xml" | "plist" | "xsd" | "dtd" | "xsl" | "xslt" | "resx" | "iml" | "storyboard"
        | "xib" => Xml,
        "md" | "markdown" | "mdown" | "mkd" | "rst" => Markdown,
        "mdx" => Mdx,
        "adoc" | "asciidoc" => AsciiDoc,
        "org" => Org,
        "tex" | "sty" | "dtx" | "ltx" | "bib" => Latex,
        "typ" => Typst,
        "txt" => Text,
        "csv" | "tsv" | "psv" => Csv,
        "sql" | "sqlite" | "sqlite3" | "db" | "psql" | "pgsql" => Database,
        "graphql" | "gql" | "graphqls" => GraphQl,
        "proto" => Proto,
        "ipynb" => Jupyter,
        "vim" | "vimrc" => Vim,
        "kdl" => Kdl,
        "mmd" | "mermaid" => Mermaid,
        "puml" | "plantuml" | "pu" => PlantUml,
        "haml" => Haml,
        "pug" | "jade" => Pug,
        "hbs" | "handlebars" | "mustache" => Handlebars,
        "ejs" => Ejs,
        "twig" => Twig,
        "jinja" | "jinja2" | "j2" => Jinja,
        "liquid" => Liquid,
        "cshtml" | "vbhtml" | "razor" => Razor,
        "xaml" | "axaml" => Xaml,
        "http" | "rest" => Http,
        "log" => Log,
        "pdf" => Pdf,
        "doc" | "docx" | "rtf" | "odt" => Word,
        "xls" | "xlsx" | "xlsm" | "ods" => Excel,
        "ppt" | "pptx" | "odp" => PowerPoint,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp" | "ico" | "icns" | "tif"
        | "tiff" | "heic" | "heif" | "psd" | "jfif" => Image,
        "svg" => Svg,
        "ttf" | "otf" | "woff" | "woff2" | "eot" | "ttc" => Font,
        "mp3" | "wav" | "flac" | "m4a" | "aac" | "ogg" | "opus" | "aiff" | "wma" => Audio,
        "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v" | "flv" | "wmv" | "mpg" | "mpeg" => Video,
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" | "rar" | "lz" | "lzma" => {
            Archive
        }
        "exe" | "msi" => Executable,
        "bin" | "so" | "dylib" | "dll" | "a" | "o" | "obj" | "lib" => Binary,
        "pem" | "key" | "pub" | "gpg" | "asc" | "keystore" | "jks" => Key,
        "crt" | "cer" | "cert" | "pfx" | "p12" | "der" | "csr" | "entitlements" => Certificate,
        "dockerfile" | "containerfile" => Docker,
        "dockerignore" => DockerIgnore,
        "mk" | "mak" => Makefile,
        "cmake" => CMake,
        "ninja" => Ninja,
        "bzl" | "bazel" => Bazel,
        "gradle" | "gradle.kts" => Gradle,
        "just" => Just,
        "lock" => Lock,
        "patch" | "diff" => Diff,
        "env" => Env,
        "ini" | "cfg" | "conf" | "config" | "properties" | "prefs" | "props" => Properties,
        "csproj" | "fsproj" | "vbproj" | "vcxproj" | "sln" | "slnx" | "vb" | "vbs" => VisualStudio,
        "nupkg" | "nuspec" => NuGet,
        "pbxproj" | "xcworkspacedata" | "xcconfig" | "xcscheme" => Xcode,
        "apk" | "aab" | "dex" | "smali" => Android,
        "prisma" => Prisma,
        "todo" => Todo,
        "nginx" | "nginxconf" => Nginx,
        _ => return None,
    };
    Some(kind)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_files_by_their_whole_name_before_their_extension() {
        assert_eq!(kind_of("Cargo.toml"), FileKind::Cargo);
        assert_eq!(kind_of("crates/ui/Cargo.lock"), FileKind::CargoLock);
        assert_eq!(kind_of("web/package.json"), FileKind::PackageJson);
        assert_eq!(kind_of("Dockerfile"), FileKind::Docker);
        assert_eq!(kind_of("deploy/Dockerfile.prod"), FileKind::Docker);
        assert_eq!(kind_of("docker-compose.dev.yml"), FileKind::DockerCompose);
        assert_eq!(kind_of(".gitignore"), FileKind::Git);
        assert_eq!(kind_of(".env.local"), FileKind::Env);
        assert_eq!(kind_of("README.md"), FileKind::Readme);
        assert_eq!(kind_of("LICENSE"), FileKind::License);
        assert_eq!(kind_of("tsconfig.node.json"), FileKind::TypeScriptConfig);
        assert_eq!(kind_of("vite.config.ts"), FileKind::Vite);
        assert_eq!(kind_of("go.sum"), FileKind::GoMod);
        assert_eq!(kind_of("Makefile"), FileKind::Makefile);
    }

    #[test]
    fn takes_the_longest_extension_it_knows() {
        assert_eq!(kind_of("src/types.d.ts"), FileKind::TypeScriptDefinitions);
        assert_eq!(kind_of("src/app.spec.ts"), FileKind::TypeScriptTest);
        assert_eq!(kind_of("src/app.ts"), FileKind::TypeScript);
        assert_eq!(kind_of("src/view.tsx"), FileKind::TypeScriptReact);
        assert_eq!(kind_of("public/jquery.min.js"), FileKind::JavaScript);
        assert_eq!(kind_of("build.gradle.kts"), FileKind::Gradle);
        assert_eq!(kind_of("app/build.custom.gradle.kts"), FileKind::Gradle);
        assert_eq!(kind_of("Main.KT"), FileKind::Kotlin);
    }

    #[test]
    fn knows_the_languages_most_code_is_written_in() {
        for (path, kind) in [
            ("main.rs", FileKind::Rust),
            ("main.go", FileKind::Go),
            ("App.java", FileKind::Java),
            ("app.py", FileKind::Python),
            ("index.js", FileKind::JavaScript),
            ("main.c", FileKind::C),
            ("main.cpp", FileKind::Cpp),
            ("Program.cs", FileKind::CSharp),
            ("ViewController.swift", FileKind::Swift),
            ("app.rb", FileKind::Ruby),
            ("index.php", FileKind::Php),
            ("main.dart", FileKind::Dart),
            ("lib.ex", FileKind::Elixir),
            ("Main.hs", FileKind::Haskell),
            ("init.lua", FileKind::Lua),
            ("build.zig", FileKind::Zig),
            ("query.sql", FileKind::Database),
            ("run.sh", FileKind::Shell),
            ("App.vue", FileKind::Vue),
            ("page.html", FileKind::Html),
            ("site.scss", FileKind::Sass),
        ] {
            assert_eq!(kind_of(path), kind, "{path}");
        }
        assert_eq!(kind_of("notes"), FileKind::File);
        assert_eq!(kind_of("archive.unknown"), FileKind::File);
    }

    #[test]
    fn workflows_are_known_by_their_folder() {
        assert_eq!(kind_of(".github/workflows/ci.yml"), FileKind::Workflow);
        assert_eq!(kind_of("config/ci.yml"), FileKind::Yaml);
    }

    #[test]
    fn every_kind_has_a_drawing_for_each_appearance() {
        let options = resvg::usvg::Options::default();
        for kind in FileKind::ALL {
            for appearance in [Appearance::Light, Appearance::Dark] {
                let tree = resvg::usvg::Tree::from_data(kind.drawing(appearance), &options)
                    .unwrap_or_else(|error| panic!("{kind:?} is a drawing: {error}"));
                assert!(tree.root().has_children(), "{kind:?} draws something");
            }
            assert_eq!(FileKind::ALL[*kind as usize], *kind);
        }
    }
}
