//! Token classes for source code, by language.
//!
//! [`code_tokens`] scans text with a small hand-written lexer per
//! [`CodeLanguage`]: comments, strings, numbers, keywords, types, function
//! names, constants and language metadata (attributes, decorators, macros,
//! tags, keys). It never fails and never allocates per byte; unknown input
//! falls back to a generic C-like scan. [`code_spans`] colours the tokens
//! with a [`CodePalette`] as [`TextSpan`]s.
//!
//! This is highlighting for reading, not parsing: it looks at one token and
//! its neighbours, so unusual code can colour imperfectly but never panics,
//! and every range starts and ends on a char boundary.

use std::ops::Range;

use crate::{Color, TextSpan};

/// A language [`code_tokens`] knows, named by a fenced block's info string.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CodeLanguage {
    /// `rust`, `rs`.
    Rust,
    /// `javascript`, `js`, `jsx`, `mjs`, `cjs`.
    JavaScript,
    /// `typescript`, `ts`, `tsx`.
    TypeScript,
    /// `python`, `py`.
    Python,
    /// `go`, `golang`.
    Go,
    /// `c`, `h`, `cpp`, `c++`, `cc`, `hpp`, `objc`.
    C,
    /// `java`, `kotlin`, `kt`, `csharp`, `cs`, `swift`, `scala`, `dart`.
    Java,
    /// `json`, `jsonc`, `json5`.
    Json,
    /// `toml`, `ini`.
    Toml,
    /// `yaml`, `yml`.
    Yaml,
    /// `sh`, `bash`, `zsh`, `shell`, `console`, `fish`.
    Shell,
    /// `css`, `scss`, `less`.
    Css,
    /// `html`, `xml`, `svg`, `vue`, `xhtml`.
    Html,
    /// `sql`, `postgres`, `mysql`, `sqlite`.
    Sql,
    /// `diff`, `patch`.
    Diff,
}

impl CodeLanguage {
    /// The language a fenced block's info string names, case-insensitively,
    /// from its first word: `"rust"`, `"rust,ignore"`, `"ts {1,3}"` and
    /// `"language-py"` all resolve. `None` for anything else.
    ///
    /// ```
    /// use rndr_core::CodeLanguage;
    /// assert_eq!(CodeLanguage::from_info("rust,no_run"), Some(CodeLanguage::Rust));
    /// assert_eq!(CodeLanguage::from_info("TSX"), Some(CodeLanguage::TypeScript));
    /// assert_eq!(CodeLanguage::from_info("mermaid"), None);
    /// ```
    pub fn from_info(info: &str) -> Option<Self> {
        let word = info
            .trim()
            .trim_start_matches(['{', '.'])
            .split([' ', '\t', ',', '{', '}', ':'])
            .next()?;
        let word = word.to_ascii_lowercase();
        let word = word.strip_prefix("language-").unwrap_or(&word);
        Some(match word {
            "rust" | "rs" => Self::Rust,
            "javascript" | "js" | "jsx" | "mjs" | "cjs" => Self::JavaScript,
            "typescript" | "ts" | "tsx" | "mts" => Self::TypeScript,
            "python" | "py" | "python3" | "py3" => Self::Python,
            "go" | "golang" => Self::Go,
            "c" | "h" | "cpp" | "c++" | "cc" | "cxx" | "hpp" | "objc" | "objective-c" => Self::C,
            "java" | "kotlin" | "kt" | "kts" | "csharp" | "cs" | "c#" | "swift" | "scala"
            | "dart" => Self::Java,
            "json" | "jsonc" | "json5" => Self::Json,
            "toml" | "ini" | "cfg" => Self::Toml,
            "yaml" | "yml" => Self::Yaml,
            "sh" | "bash" | "zsh" | "shell" | "console" | "fish" | "shellsession" => Self::Shell,
            "css" | "scss" | "less" => Self::Css,
            "html" | "xml" | "svg" | "vue" | "xhtml" | "plist" => Self::Html,
            "sql" | "postgres" | "postgresql" | "mysql" | "sqlite" | "psql" => Self::Sql,
            "diff" | "patch" => Self::Diff,
            _ => return None,
        })
    }
}

/// What a range of code is. [`CodePalette::color`] maps each to a colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CodeToken {
    /// Reserved words: `fn`, `if`, `return`, `SELECT`.
    Keyword,
    /// Type names: built-ins (`u32`, `string`) and capitalised identifiers.
    Type,
    /// A name being defined as or called like a function.
    Function,
    /// String and character literals.
    String,
    /// Numeric literals, including hex colours in CSS.
    Number,
    /// `true`, `false`, `null`, `None`, `nil` and `ALL_CAPS` names.
    Constant,
    /// Line and block comments.
    Comment,
    /// Attributes, decorators, macros, preprocessor lines, lifetimes, shell
    /// variables, markup tags and configuration keys.
    Meta,
    /// An added line in a diff.
    Inserted,
    /// A removed line in a diff.
    Deleted,
}

/// Colours for each [`CodeToken`]. Text between tokens keeps its own colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CodePalette {
    /// [`CodeToken::Keyword`].
    pub keyword: Color,
    /// [`CodeToken::Type`].
    pub type_name: Color,
    /// [`CodeToken::Function`].
    pub function: Color,
    /// [`CodeToken::String`] and [`CodeToken::Inserted`].
    pub string: Color,
    /// [`CodeToken::Number`] and [`CodeToken::Constant`].
    pub number: Color,
    /// [`CodeToken::Comment`].
    pub comment: Color,
    /// [`CodeToken::Meta`].
    pub meta: Color,
    /// [`CodeToken::Deleted`].
    pub deleted: Color,
}

impl CodePalette {
    /// The colour for `token`.
    pub fn color(&self, token: CodeToken) -> Color {
        match token {
            CodeToken::Keyword => self.keyword,
            CodeToken::Type => self.type_name,
            CodeToken::Function => self.function,
            CodeToken::String | CodeToken::Inserted => self.string,
            CodeToken::Number | CodeToken::Constant => self.number,
            CodeToken::Comment => self.comment,
            CodeToken::Meta => self.meta,
            CodeToken::Deleted => self.deleted,
        }
    }
}

/// `text` coloured by `palette` as non-overlapping spans in byte order, one
/// per run of the same colour. Text outside every span is plain code.
/// `None` uses a generic C-like scan.
///
/// ```
/// use rndr_core::{code_spans, CodeLanguage, CodePalette, MarkdownTheme};
/// let palette = MarkdownTheme::default().code_palette();
/// let text = "let n = 42; // answer";
/// let spans = code_spans(text, Some(CodeLanguage::Rust), &palette);
/// let colored: Vec<_> = spans.iter().map(|s| &text[s.start..s.end]).collect();
/// assert_eq!(colored, ["let", "42", "// answer"]);
/// ```
pub fn code_spans(
    text: &str,
    language: Option<CodeLanguage>,
    palette: &CodePalette,
) -> Vec<TextSpan> {
    let mut spans: Vec<TextSpan> = Vec::new();
    for (range, token) in code_tokens(text, language) {
        let color = palette.color(token);
        match spans.last_mut() {
            Some(last) if last.end == range.start && last.color == color => last.end = range.end,
            _ => spans.push(TextSpan::new(range.start, range.end, color)),
        }
    }
    spans
}

/// Classified ranges of `text` in byte order, non-overlapping, each on char
/// boundaries. Unclassified text (punctuation, plain identifiers, spaces)
/// has no range. `None` uses a generic C-like scan.
///
/// ```
/// use rndr_core::{code_tokens, CodeLanguage, CodeToken};
/// let text = "def area(r):\n    return PI * r ** 2  # circle";
/// let tokens: Vec<_> = code_tokens(text, Some(CodeLanguage::Python))
///     .into_iter()
///     .map(|(range, token)| (&text[range], token))
///     .collect();
/// assert_eq!(tokens[..2], [("def", CodeToken::Keyword), ("area", CodeToken::Function)]);
/// assert!(tokens.contains(&("PI", CodeToken::Constant)));
/// assert!(tokens.contains(&("# circle", CodeToken::Comment)));
/// ```
pub fn code_tokens(text: &str, language: Option<CodeLanguage>) -> Vec<(Range<usize>, CodeToken)> {
    let mut out = Tokens(Vec::new());
    match language {
        Some(CodeLanguage::Diff) => diff(text, &mut out),
        Some(CodeLanguage::Html) => markup(text, &mut out),
        Some(CodeLanguage::Css) => css(text, &mut out),
        Some(language) => Scanner::new(text, grammar(language)).run(&mut out),
        None => Scanner::new(text, &GENERIC).run(&mut out),
    }
    out.0
}

struct Tokens(Vec<(Range<usize>, CodeToken)>);

impl Tokens {
    fn push(&mut self, start: usize, end: usize, token: CodeToken) {
        if end <= start {
            return;
        }
        if let Some((last, kind)) = self.0.last_mut() {
            if last.end == start && *kind == token {
                last.end = end;
                return;
            }
        }
        self.0.push((start..end, token));
    }
}

/// How a `key = value` or `key: value` line marks its key.
#[derive(Clone, Copy, PartialEq)]
enum Keys {
    None,
    /// A quoted string followed by `:` (JSON).
    Quoted,
    /// A bare or quoted key before `sep` at the start of a line.
    Line(u8),
}

struct Grammar {
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    /// Quote bytes; a backtick string may span lines.
    quotes: &'static [u8],
    /// `'` only quotes when no identifier character comes right before it.
    keywords: &'static [&'static str],
    types: &'static [&'static str],
    constants: &'static [&'static str],
    /// Words that name the following identifier as a function.
    definers: &'static [&'static str],
    /// Capitalised identifiers are types.
    capitals: bool,
    ignore_case: bool,
    rust: bool,
    python: bool,
    /// `#` at the start of a line begins a preprocessor directive.
    preprocessor: bool,
    /// `@name` is metadata.
    at_meta: bool,
    shell: bool,
    keys: Keys,
}

const BASE: Grammar = Grammar {
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: b"\"'",
    keywords: &[],
    types: &[],
    constants: &["false", "null", "true"],
    definers: &[],
    capitals: true,
    ignore_case: false,
    rust: false,
    python: false,
    preprocessor: false,
    at_meta: false,
    shell: false,
    keys: Keys::None,
};

const GENERIC: Grammar = Grammar {
    line_comments: &["//", "#"],
    quotes: b"\"'`",
    keywords: &[
        "as",
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "def",
        "default",
        "do",
        "else",
        "enum",
        "export",
        "extends",
        "fn",
        "for",
        "from",
        "func",
        "function",
        "if",
        "impl",
        "import",
        "in",
        "interface",
        "let",
        "loop",
        "match",
        "mod",
        "mut",
        "new",
        "package",
        "pub",
        "return",
        "self",
        "static",
        "struct",
        "switch",
        "throw",
        "trait",
        "try",
        "type",
        "use",
        "var",
        "where",
        "while",
        "yield",
    ],
    constants: &[
        "False",
        "None",
        "True",
        "false",
        "nil",
        "null",
        "true",
        "undefined",
    ],
    definers: &["def", "fn", "func", "function"],
    ..BASE
};

const RUST: Grammar = Grammar {
    keywords: &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
        "extern", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut",
        "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "type",
        "unsafe", "use", "where", "while", "yield",
    ],
    types: &[
        "bool", "char", "f32", "f64", "i128", "i16", "i32", "i64", "i8", "isize", "str", "u128",
        "u16", "u32", "u64", "u8", "usize",
    ],
    constants: &["false", "true"],
    definers: &["fn"],
    rust: true,
    ..BASE
};

const JAVASCRIPT: Grammar = Grammar {
    quotes: b"\"'`",
    keywords: &[
        "as",
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "debugger",
        "default",
        "delete",
        "do",
        "else",
        "export",
        "extends",
        "finally",
        "for",
        "from",
        "function",
        "get",
        "if",
        "import",
        "in",
        "instanceof",
        "let",
        "new",
        "of",
        "return",
        "set",
        "static",
        "super",
        "switch",
        "this",
        "throw",
        "try",
        "typeof",
        "var",
        "void",
        "while",
        "with",
        "yield",
    ],
    constants: &["NaN", "false", "Infinity", "null", "true", "undefined"],
    definers: &["function"],
    at_meta: true,
    ..BASE
};

const TYPESCRIPT: Grammar = Grammar {
    keywords: &[
        "abstract",
        "as",
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "declare",
        "default",
        "delete",
        "do",
        "else",
        "enum",
        "export",
        "extends",
        "finally",
        "for",
        "from",
        "function",
        "get",
        "if",
        "implements",
        "import",
        "in",
        "infer",
        "instanceof",
        "interface",
        "is",
        "keyof",
        "let",
        "namespace",
        "new",
        "of",
        "private",
        "protected",
        "public",
        "readonly",
        "return",
        "satisfies",
        "set",
        "static",
        "super",
        "switch",
        "this",
        "throw",
        "try",
        "type",
        "typeof",
        "var",
        "void",
        "while",
        "yield",
    ],
    types: &[
        "any", "bigint", "boolean", "never", "number", "object", "string", "symbol", "unknown",
    ],
    ..JAVASCRIPT
};

const PYTHON: Grammar = Grammar {
    line_comments: &["#"],
    block_comment: None,
    keywords: &[
        "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
        "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is",
        "lambda", "match", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
        "with", "yield",
    ],
    types: &[
        "bool", "bytes", "dict", "float", "int", "list", "object", "set", "str", "tuple",
    ],
    constants: &["False", "None", "True", "self"],
    definers: &["def", "class"],
    python: true,
    at_meta: true,
    ..BASE
};

const GO: Grammar = Grammar {
    quotes: b"\"'`",
    keywords: &[
        "break",
        "case",
        "chan",
        "const",
        "continue",
        "default",
        "defer",
        "else",
        "fallthrough",
        "for",
        "func",
        "go",
        "goto",
        "if",
        "import",
        "interface",
        "map",
        "package",
        "range",
        "return",
        "select",
        "struct",
        "switch",
        "type",
        "var",
    ],
    types: &[
        "any",
        "bool",
        "byte",
        "complex128",
        "complex64",
        "error",
        "float32",
        "float64",
        "int",
        "int16",
        "int32",
        "int64",
        "int8",
        "rune",
        "string",
        "uint",
        "uint16",
        "uint32",
        "uint64",
        "uint8",
        "uintptr",
    ],
    constants: &["false", "iota", "nil", "true"],
    definers: &["func"],
    capitals: false,
    ..BASE
};

const C: Grammar = Grammar {
    keywords: &[
        "auto",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "constexpr",
        "continue",
        "default",
        "delete",
        "do",
        "else",
        "enum",
        "explicit",
        "extern",
        "for",
        "friend",
        "goto",
        "if",
        "inline",
        "namespace",
        "new",
        "noexcept",
        "operator",
        "private",
        "protected",
        "public",
        "register",
        "return",
        "sizeof",
        "static",
        "struct",
        "switch",
        "template",
        "this",
        "throw",
        "try",
        "typedef",
        "typename",
        "union",
        "using",
        "virtual",
        "volatile",
        "while",
    ],
    types: &[
        "bool", "char", "double", "float", "int", "int16_t", "int32_t", "int64_t", "int8_t",
        "long", "short", "signed", "size_t", "uint16_t", "uint32_t", "uint64_t", "uint8_t",
        "unsigned", "void",
    ],
    constants: &["NULL", "false", "nullptr", "true"],
    preprocessor: true,
    ..BASE
};

const JAVA: Grammar = Grammar {
    quotes: b"\"'`",
    keywords: &[
        "abstract",
        "as",
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "data",
        "default",
        "do",
        "else",
        "enum",
        "extends",
        "extension",
        "final",
        "finally",
        "for",
        "fun",
        "func",
        "guard",
        "if",
        "implements",
        "import",
        "in",
        "init",
        "interface",
        "internal",
        "is",
        "let",
        "namespace",
        "new",
        "object",
        "open",
        "override",
        "package",
        "private",
        "protected",
        "protocol",
        "public",
        "return",
        "sealed",
        "self",
        "static",
        "struct",
        "super",
        "switch",
        "this",
        "throw",
        "throws",
        "try",
        "using",
        "val",
        "var",
        "void",
        "when",
        "where",
        "while",
    ],
    types: &[
        "Any", "Bool", "Double", "Float", "Int", "String", "boolean", "byte", "char", "double",
        "float", "int", "long", "short", "string",
    ],
    constants: &["false", "nil", "null", "true"],
    definers: &["fun", "func"],
    at_meta: true,
    ..BASE
};

const JSON: Grammar = Grammar {
    line_comments: &["//"],
    quotes: b"\"",
    capitals: false,
    keys: Keys::Quoted,
    ..BASE
};

const TOML: Grammar = Grammar {
    line_comments: &["#", ";"],
    block_comment: None,
    capitals: false,
    keys: Keys::Line(b'='),
    ..BASE
};

const YAML: Grammar = Grammar {
    line_comments: &["#"],
    block_comment: None,
    constants: &[
        "False", "No", "Null", "True", "Yes", "false", "no", "null", "true", "yes", "~",
    ],
    capitals: false,
    keys: Keys::Line(b':'),
    ..BASE
};

const SHELL: Grammar = Grammar {
    line_comments: &["#"],
    block_comment: None,
    quotes: b"\"'`",
    keywords: &[
        "case", "do", "done", "elif", "else", "esac", "export", "fi", "for", "function", "if",
        "in", "local", "readonly", "return", "select", "then", "until", "while",
    ],
    constants: &["false", "true"],
    definers: &["function"],
    capitals: false,
    shell: true,
    ..BASE
};

const SQL: Grammar = Grammar {
    line_comments: &["--"],
    keywords: &[
        "add",
        "all",
        "alter",
        "and",
        "as",
        "asc",
        "begin",
        "between",
        "by",
        "case",
        "check",
        "column",
        "commit",
        "constraint",
        "create",
        "cross",
        "database",
        "default",
        "delete",
        "desc",
        "distinct",
        "drop",
        "else",
        "end",
        "exists",
        "foreign",
        "from",
        "full",
        "group",
        "having",
        "if",
        "in",
        "index",
        "inner",
        "insert",
        "into",
        "is",
        "join",
        "key",
        "left",
        "like",
        "limit",
        "not",
        "offset",
        "on",
        "or",
        "order",
        "outer",
        "primary",
        "references",
        "returning",
        "right",
        "rollback",
        "select",
        "set",
        "table",
        "then",
        "union",
        "unique",
        "update",
        "values",
        "view",
        "when",
        "where",
        "with",
    ],
    types: &[
        "bigint",
        "blob",
        "boolean",
        "char",
        "date",
        "decimal",
        "float",
        "int",
        "integer",
        "json",
        "jsonb",
        "numeric",
        "real",
        "serial",
        "smallint",
        "text",
        "timestamp",
        "uuid",
        "varchar",
    ],
    constants: &["false", "null", "true"],
    capitals: false,
    ignore_case: true,
    ..BASE
};

fn grammar(language: CodeLanguage) -> &'static Grammar {
    match language {
        CodeLanguage::Rust => &RUST,
        CodeLanguage::JavaScript => &JAVASCRIPT,
        CodeLanguage::TypeScript => &TYPESCRIPT,
        CodeLanguage::Python => &PYTHON,
        CodeLanguage::Go => &GO,
        CodeLanguage::C => &C,
        CodeLanguage::Java => &JAVA,
        CodeLanguage::Json => &JSON,
        CodeLanguage::Toml => &TOML,
        CodeLanguage::Yaml => &YAML,
        CodeLanguage::Shell => &SHELL,
        CodeLanguage::Sql => &SQL,
        CodeLanguage::Diff | CodeLanguage::Html | CodeLanguage::Css => &GENERIC,
    }
}

fn ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

fn ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// Byte after the line containing `i`, before its newline.
fn line_end(bytes: &[u8], i: usize) -> usize {
    bytes[i..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(bytes.len(), |n| i + n)
}

fn skip_spaces(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    i
}

struct Scanner<'a> {
    text: &'a str,
    bytes: &'a [u8],
    g: &'static Grammar,
    i: usize,
    /// The previous word defines the next identifier as a function.
    define: bool,
    /// Shell: the next word is a command.
    command: bool,
}

impl<'a> Scanner<'a> {
    fn new(text: &'a str, g: &'static Grammar) -> Self {
        Self {
            text,
            bytes: text.as_bytes(),
            g,
            i: 0,
            define: false,
            command: true,
        }
    }

    fn at(&self, s: &str) -> bool {
        self.bytes[self.i..].starts_with(s.as_bytes())
    }

    fn line_start(&self) -> bool {
        self.bytes[..self.i]
            .iter()
            .rev()
            .take_while(|&&b| b != b'\n')
            .all(|&b| b == b' ' || b == b'\t')
    }

    fn run(mut self, out: &mut Tokens) {
        while self.i < self.bytes.len() {
            if self.line_start() {
                if let Keys::Line(sep) = self.g.keys {
                    self.line_key(sep, out);
                }
            }
            if self.i < self.bytes.len() {
                self.step(out);
            }
        }
    }

    /// A `[table]` header or a `key =`/`key:` at the start of a line.
    fn line_key(&mut self, sep: u8, out: &mut Tokens) {
        let bytes = self.bytes;
        let mut i = skip_spaces(bytes, self.i);
        if sep == b'=' && bytes.get(i) == Some(&b'[') {
            let end = line_end(bytes, i);
            let close = bytes[i..end].iter().rposition(|&b| b == b']');
            if let Some(close) = close {
                out.push(i, i + close + 1, CodeToken::Meta);
                self.i = i + close + 1;
            }
            return;
        }
        if sep == b':' && bytes.get(i) == Some(&b'-') && bytes.get(i + 1) == Some(&b' ') {
            i = skip_spaces(bytes, i + 1);
        }
        let start = i;
        if matches!(bytes.get(i), Some(b'"' | b'\'')) {
            let quote = bytes[i];
            i += 1;
            while i < bytes.len() && bytes[i] != quote && bytes[i] != b'\n' {
                i += 1;
            }
            i = (i + 1).min(bytes.len());
        } else {
            while i < bytes.len()
                && (ident_continue(bytes[i]) || matches!(bytes[i], b'-' | b'.' | b'/'))
            {
                i += 1;
            }
        }
        let key_end = i;
        let i = skip_spaces(bytes, i);
        let follows = bytes.get(i + 1).is_none_or(|b| b.is_ascii_whitespace());
        if key_end > start && bytes.get(i) == Some(&sep) && (sep == b'=' || follows) {
            out.push(start, key_end, CodeToken::Meta);
            self.i = i + 1;
        }
    }

    fn step(&mut self, out: &mut Tokens) {
        let g = self.g;
        let bytes = self.bytes;
        let b = bytes[self.i];
        let start = self.i;
        if b == b'\n' {
            self.command = true;
            self.i += 1;
            return;
        }
        if let Some(prefix) = g.line_comments.iter().find(|p| self.at(p)) {
            let shell_hash = *prefix == "#" && (g.shell || g.keys != Keys::None);
            let spaced = start == 0 || bytes[start - 1].is_ascii_whitespace();
            let attribute = g.rust
                && bytes
                    .get(start + 1)
                    .is_some_and(|&n| n == b'[' || n == b'!');
            if (!shell_hash || spaced) && !attribute {
                self.i = line_end(bytes, start);
                out.push(start, self.i, CodeToken::Comment);
                return;
            }
        }
        if let Some((open, close)) = g.block_comment {
            if self.at(open) {
                let body = start + open.len();
                self.i = if g.rust {
                    // Rust block comments nest: close at the matching depth.
                    let mut depth = 1usize;
                    let mut i = body;
                    while i < bytes.len() && depth > 0 {
                        if bytes[i..].starts_with(open.as_bytes()) {
                            depth += 1;
                            i += open.len();
                        } else if bytes[i..].starts_with(close.as_bytes()) {
                            depth -= 1;
                            i += close.len();
                        } else {
                            i += 1;
                        }
                    }
                    i
                } else {
                    self.text[body..]
                        .find(close)
                        .map_or(bytes.len(), |n| body + n + close.len())
                };
                out.push(start, self.i, CodeToken::Comment);
                return;
            }
        }
        if g.preprocessor && b == b'#' && self.line_start() {
            self.i = line_end(bytes, start);
            out.push(start, self.i, CodeToken::Meta);
            return;
        }
        if g.rust && b == b'#' && matches!(bytes.get(start + 1), Some(b'[' | b'!')) {
            self.i = bracket_end(bytes, start);
            out.push(start, self.i, CodeToken::Meta);
            return;
        }
        if g.rust && b == b'\'' && !self.char_literal() {
            self.i += 1;
            while self.i < bytes.len() && ident_continue(bytes[self.i]) {
                self.i += 1;
            }
            out.push(start, self.i, CodeToken::Meta);
            return;
        }
        if g.at_meta && b == b'@' && bytes.get(start + 1).is_some_and(|&n| ident_start(n)) {
            self.i += 1;
            while self.i < bytes.len() && (ident_continue(bytes[self.i]) || bytes[self.i] == b'.') {
                self.i += 1;
            }
            out.push(start, self.i, CodeToken::Meta);
            return;
        }
        if g.shell && b == b'$' {
            self.shell_variable(out);
            return;
        }
        if g.quotes.contains(&b) && (b != b'\'' || start == 0 || !ident_continue(bytes[start - 1]))
        {
            self.string(start, out);
            return;
        }
        if b.is_ascii_digit()
            || (b == b'-'
                && g.keys != Keys::None
                && bytes.get(start + 1).is_some_and(u8::is_ascii_digit))
        {
            if start > 0 && ident_continue(bytes[start - 1]) {
                self.i += 1;
                return;
            }
            self.i += 1;
            while self.i < bytes.len() {
                let c = bytes[self.i];
                let dot = c == b'.' && bytes.get(self.i + 1).is_some_and(u8::is_ascii_digit);
                let sign = matches!(c, b'+' | b'-') && matches!(bytes[self.i - 1], b'e' | b'E');
                if c.is_ascii_alphanumeric() || c == b'_' || dot || sign {
                    self.i += if dot { 2 } else { 1 };
                } else {
                    break;
                }
            }
            out.push(start, self.i, CodeToken::Number);
            return;
        }
        if ident_start(b) {
            self.word(out);
            return;
        }
        if g.shell && matches!(b, b'|' | b';' | b'&' | b'(') {
            self.command = true;
        }
        self.i += 1;
        // Keep multi-byte characters whole.
        while self.i < bytes.len() && !self.text.is_char_boundary(self.i) {
            self.i += 1;
        }
    }

    /// A Rust `'x'` or `'\n'`, rather than a `'a` lifetime.
    fn char_literal(&self) -> bool {
        let rest = &self.text[self.i + 1..];
        if rest.starts_with('\\') {
            return true;
        }
        let mut chars = rest.chars();
        chars.next().is_some() && chars.next() == Some('\'')
    }

    fn shell_variable(&mut self, out: &mut Tokens) {
        let bytes = self.bytes;
        let start = self.i;
        self.i += 1;
        match bytes.get(self.i) {
            Some(b'{') => {
                while self.i < bytes.len() && bytes[self.i] != b'}' && bytes[self.i] != b'\n' {
                    self.i += 1;
                }
                self.i = (self.i + 1).min(bytes.len());
            }
            Some(b'(') => {
                self.command = true;
                return;
            }
            Some(&c) if ident_start(c) => {
                while self.i < bytes.len() && ident_continue(bytes[self.i]) {
                    self.i += 1;
                }
            }
            Some(&c) if c.is_ascii_digit() || b"@#?*!$-".contains(&c) => self.i += 1,
            _ => return,
        }
        out.push(start, self.i, CodeToken::Meta);
    }

    fn string(&mut self, start: usize, out: &mut Tokens) {
        let bytes = self.bytes;
        let quote = bytes[self.i];
        let triple = self.g.python
            && bytes.get(self.i + 1) == Some(&quote)
            && bytes.get(self.i + 2) == Some(&quote);
        let raw = self.g.shell && quote == b'\'';
        let multiline = quote == b'`' || triple || self.g.shell;
        self.i += if triple { 3 } else { 1 };
        while self.i < bytes.len() {
            let c = bytes[self.i];
            if c == b'\\' && !raw {
                self.i = (self.i + 2).min(bytes.len());
                continue;
            }
            if c == b'\n' && !multiline {
                break;
            }
            if c == quote {
                if !triple {
                    self.i += 1;
                    break;
                }
                if bytes.get(self.i + 1) == Some(&quote) && bytes.get(self.i + 2) == Some(&quote) {
                    self.i += 3;
                    break;
                }
            }
            self.i += 1;
        }
        while self.i < bytes.len() && !self.text.is_char_boundary(self.i) {
            self.i += 1;
        }
        let key = self.g.keys == Keys::Quoted && {
            let next = skip_spaces(bytes, self.i);
            bytes.get(next) == Some(&b':')
        };
        out.push(
            start,
            self.i,
            if key {
                CodeToken::Meta
            } else {
                CodeToken::String
            },
        );
        self.command = false;
    }

    /// A Rust `r"…"`/`r#"…"#` raw string starting at `start`, if one does.
    fn raw_string(&mut self, start: usize, out: &mut Tokens) -> bool {
        let bytes = self.bytes;
        let mut i = self.i;
        let mut hashes = 0;
        while bytes.get(i) == Some(&b'#') {
            hashes += 1;
            i += 1;
        }
        if bytes.get(i) != Some(&b'"') {
            return false;
        }
        let close: String = std::iter::once('"')
            .chain(std::iter::repeat_n('#', hashes))
            .collect();
        let body = i + 1;
        self.i = self.text[body..]
            .find(&close)
            .map_or(bytes.len(), |n| body + n + close.len());
        out.push(start, self.i, CodeToken::String);
        true
    }

    fn word(&mut self, out: &mut Tokens) {
        let g = self.g;
        let bytes = self.bytes;
        let start = self.i;
        while self.i < bytes.len()
            && (ident_continue(bytes[self.i])
                || (g.shell && bytes[self.i] == b'-')
                || (bytes[self.i] == b'$' && g.quotes.contains(&b'`') && !g.shell))
        {
            self.i += 1;
        }
        let word = &self.text[start..self.i];
        let next = bytes.get(self.i).copied();
        // String prefixes: Rust b"…"/r"…", Python f"…"/rb'…'.
        if g.rust
            && matches!(word, "r" | "br")
            && matches!(next, Some(b'"' | b'#'))
            && self.raw_string(start, out)
        {
            return;
        }
        let prefix = (g.rust && word == "b")
            || (g.python && word.len() <= 2 && word.chars().all(|c| "rRbBfFuU".contains(c)));
        if prefix && next.is_some_and(|n| g.quotes.contains(&n)) {
            self.string(start, out);
            return;
        }
        let define = std::mem::take(&mut self.define);
        let command = std::mem::take(&mut self.command);
        let lower;
        let key = if g.ignore_case {
            lower = word.to_ascii_lowercase();
            lower.as_str()
        } else {
            word
        };
        let token = if g.keywords.contains(&key) {
            self.define = g.definers.contains(&key);
            self.command = g.shell;
            Some(CodeToken::Keyword)
        } else if g.constants.contains(&key) {
            Some(CodeToken::Constant)
        } else if g.types.contains(&key) {
            Some(CodeToken::Type)
        } else if g.rust && next == Some(b'!') && bytes.get(self.i + 1) != Some(&b'=') {
            self.i += 1;
            Some(CodeToken::Meta)
        } else if define {
            Some(CodeToken::Function)
        } else if g.shell {
            let assign = next == Some(b'=');
            self.command = command && assign;
            (command && !assign).then_some(CodeToken::Function)
        } else if bytes.get(skip_spaces(bytes, self.i)) == Some(&b'(') {
            Some(CodeToken::Function)
        } else if g.capitals && is_constant_case(word) {
            Some(CodeToken::Constant)
        } else if g.capitals && word.starts_with(|c: char| c.is_ascii_uppercase()) {
            Some(CodeToken::Type)
        } else {
            None
        };
        if let Some(token) = token {
            out.push(start, self.i, token);
        }
    }
}

/// `ALL_CAPS` with at least two letters.
fn is_constant_case(word: &str) -> bool {
    word.bytes().filter(u8::is_ascii_uppercase).count() >= 2
        && word
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// End of a `#[…]` or `#![…]` attribute, past its matching bracket.
fn bracket_end(bytes: &[u8], start: usize) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'[' => depth += 1,
            b']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            b'\n' if depth == 0 => return i,
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}

fn diff(text: &str, out: &mut Tokens) {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let end = at + line.trim_end_matches(['\n', '\r']).len();
        let token = if line.starts_with("+++") || line.starts_with("---") || line.starts_with("@@")
        {
            Some(CodeToken::Meta)
        } else if line.starts_with('+') {
            Some(CodeToken::Inserted)
        } else if line.starts_with('-') {
            Some(CodeToken::Deleted)
        } else if line.starts_with("diff ") || line.starts_with("index ") {
            Some(CodeToken::Comment)
        } else {
            None
        };
        if let Some(token) = token {
            out.push(at, end, token);
        }
        at += line.len();
    }
}

fn markup(text: &str, out: &mut Tokens) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"<!--") {
            let end = text[i + 4..]
                .find("-->")
                .map_or(bytes.len(), |n| i + 4 + n + 3);
            out.push(i, end, CodeToken::Comment);
            i = end;
            continue;
        }
        if bytes[i] == b'&' {
            let end = bytes[i..]
                .iter()
                .take(12)
                .position(|&b| b == b';')
                .map(|n| i + n + 1);
            if let Some(end) = end {
                if bytes[i + 1..end - 1]
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || *b == b'#')
                {
                    out.push(i, end, CodeToken::Constant);
                    i = end;
                    continue;
                }
            }
        }
        if bytes[i] == b'<'
            && bytes
                .get(i + 1)
                .is_some_and(|&b| ident_start(b) || b"/!?".contains(&b))
        {
            i = tag(text, i, out);
            continue;
        }
        i += 1;
    }
}

/// A `<name attr="value">` tag starting at `start`; returns the byte after it.
fn tag(text: &str, start: usize, out: &mut Tokens) -> usize {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    while i < bytes.len() && b"/!?".contains(&bytes[i]) {
        i += 1;
    }
    let name = i;
    while i < bytes.len() && (ident_continue(bytes[i]) || matches!(bytes[i], b'-' | b':' | b'.')) {
        i += 1;
    }
    out.push(name, i, CodeToken::Meta);
    while i < bytes.len() && bytes[i] != b'>' {
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            let end = bytes[i + 1..]
                .iter()
                .position(|&c| c == b)
                .map_or(bytes.len(), |n| i + n + 2);
            out.push(i, end, CodeToken::String);
            i = end;
        } else if ident_start(b) {
            let s = i;
            while i < bytes.len() && (ident_continue(bytes[i]) || matches!(bytes[i], b'-' | b':')) {
                i += 1;
            }
            out.push(s, i, CodeToken::Type);
        } else {
            i += 1;
        }
    }
    (i + 1).min(bytes.len())
}

fn css(text: &str, out: &mut Tokens) {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if bytes[i..].starts_with(b"/*") {
            let end = text[i + 2..]
                .find("*/")
                .map_or(bytes.len(), |n| i + 2 + n + 2);
            out.push(i, end, CodeToken::Comment);
            i = end;
            continue;
        }
        match b {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b'"' | b'\'' => {
                let end = bytes[i + 1..]
                    .iter()
                    .position(|&c| c == b || c == b'\n')
                    .map_or(bytes.len(), |n| i + n + 2)
                    .min(bytes.len());
                out.push(i, end, CodeToken::String);
                i = end;
                continue;
            }
            b'@' | b'!' if bytes.get(i + 1).is_some_and(|&c| ident_start(c)) => {
                let s = i;
                i += 1;
                while i < bytes.len() && (ident_continue(bytes[i]) || bytes[i] == b'-') {
                    i += 1;
                }
                out.push(s, i, CodeToken::Keyword);
                continue;
            }
            b'#' if depth > 0 => {
                let s = i;
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
                    i += 1;
                }
                out.push(s, i, CodeToken::Number);
                continue;
            }
            _ => {}
        }
        let number = b.is_ascii_digit()
            || (b == b'.' && depth > 0 && bytes.get(i + 1).is_some_and(u8::is_ascii_digit));
        if number && (i == 0 || !(ident_continue(bytes[i - 1]) || bytes[i - 1] == b'-')) {
            let s = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'%'))
            {
                i += 1;
            }
            out.push(s, i, CodeToken::Number);
            continue;
        }
        if ident_start(b)
            || (b == b'-'
                && bytes
                    .get(i + 1)
                    .is_some_and(|&c| ident_start(c) || c == b'-'))
        {
            let s = i;
            while i < bytes.len() && (ident_continue(bytes[i]) || bytes[i] == b'-') {
                i += 1;
            }
            let after = skip_spaces(bytes, i);
            let token = match bytes.get(after) {
                Some(b'(') => Some(CodeToken::Function),
                Some(b':') if depth > 0 => Some(CodeToken::Meta),
                _ if depth == 0 => Some(CodeToken::Type),
                _ => None,
            };
            if let Some(token) = token {
                out.push(s, i, token);
            }
            continue;
        }
        i += 1;
        while i < bytes.len() && !text.is_char_boundary(i) {
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(text: &str, language: CodeLanguage) -> Vec<(&str, CodeToken)> {
        code_tokens(text, Some(language))
            .into_iter()
            .map(|(range, token)| (&text[range], token))
            .collect()
    }

    use CodeToken::*;

    #[test]
    fn line_keys_at_the_end_of_input_do_not_overrun() {
        assert_eq!(
            tokens("[package]", CodeLanguage::Toml),
            [("[package]", Meta)]
        );
        assert_eq!(tokens("name =", CodeLanguage::Toml), [("name", Meta)]);
        assert_eq!(
            tokens("a = 1\n[deps]", CodeLanguage::Toml).last(),
            Some(&("[deps]", Meta))
        );
        assert_eq!(tokens("name:", CodeLanguage::Yaml), [("name", Meta)]);
    }

    #[test]
    fn rust_tokens_cover_attributes_macros_lifetimes_and_raw_strings() {
        let text = "#[derive(Debug)]\npub fn get<'a>(s: &'a str) -> Option<u8> {\n    let c = 'x';\n    println!(r#\"{s} \"q\"\"#, 0x1F, 1.5e-3);\n    MAX_LEN // done\n}";
        let got = tokens(text, CodeLanguage::Rust);
        for want in [
            ("#[derive(Debug)]", Meta),
            ("pub", Keyword),
            ("fn", Keyword),
            ("get", Function),
            ("'a", Meta),
            ("str", Type),
            ("Option", Type),
            ("u8", Type),
            ("'x'", String),
            ("println!", Meta),
            ("r#\"{s} \"q\"\"#", String),
            ("0x1F", Number),
            ("1.5e-3", Number),
            ("MAX_LEN", Constant),
            ("// done", Comment),
        ] {
            assert!(got.contains(&want), "{want:?} in {got:?}");
        }
    }

    #[test]
    fn ranges_are_ordered_disjoint_and_on_char_boundaries() {
        let text = "let ñ = \"día\"; // ünïcode ✓\nfn ß() { 'é' }";
        for language in [
            None,
            Some(CodeLanguage::Rust),
            Some(CodeLanguage::Css),
            Some(CodeLanguage::Html),
        ] {
            let got = code_tokens(text, language);
            let mut at = 0;
            for (range, _) in &got {
                assert!(range.start >= at && range.end > range.start, "{got:?}");
                assert!(text.is_char_boundary(range.start) && text.is_char_boundary(range.end));
                at = range.end;
            }
        }
    }

    #[test]
    fn python_strings_decorators_and_definitions() {
        let text = "@cache\ndef f(x):\n    \"\"\"Doc\n    more\"\"\"\n    return f'{x}' if x is not None else 0";
        let got = tokens(text, CodeLanguage::Python);
        for want in [
            ("@cache", Meta),
            ("def", Keyword),
            ("f", Function),
            ("\"\"\"Doc\n    more\"\"\"", String),
            ("f'{x}'", String),
            ("None", Constant),
            ("0", Number),
        ] {
            assert!(got.contains(&want), "{want:?} in {got:?}");
        }
    }

    #[test]
    fn config_languages_mark_keys() {
        let json = tokens(
            "{\"name\": \"rndr\", \"n\": -2, \"ok\": true}",
            CodeLanguage::Json,
        );
        assert_eq!(
            json,
            [
                ("\"name\"", Meta),
                ("\"rndr\"", String),
                ("\"n\"", Meta),
                ("-2", Number),
                ("\"ok\"", Meta),
                ("true", Constant),
            ]
        );
        let toml = tokens(
            "[package]\nname = \"rndr\" # crate\nedition = 2021",
            CodeLanguage::Toml,
        );
        assert_eq!(
            toml,
            [
                ("[package]", Meta),
                ("name", Meta),
                ("\"rndr\"", String),
                ("# crate", Comment),
                ("edition", Meta),
                ("2021", Number),
            ]
        );
        let yaml = tokens("on:\n  - push\nenv:\n  CI: true # yes", CodeLanguage::Yaml);
        assert_eq!(
            yaml,
            [
                ("on", Meta),
                ("env", Meta),
                ("CI", Meta),
                ("true", Constant),
                ("# yes", Comment)
            ]
        );
    }

    #[test]
    fn shell_commands_variables_and_comments() {
        let got = tokens(
            "# build\nFOO=1 cargo test \"$X\" | grep ok && echo ${HOME}",
            CodeLanguage::Shell,
        );
        assert_eq!(
            got,
            [
                ("# build", Comment),
                ("1", Number),
                ("cargo", Function),
                ("\"$X\"", String),
                ("grep", Function),
                ("echo", Function),
                ("${HOME}", Meta),
            ]
        );
    }

    #[test]
    fn diff_markup_css_and_sql() {
        let diff = tokens("@@ -1 +1 @@\n-old\n+new\n same", CodeLanguage::Diff);
        assert_eq!(
            diff,
            [("@@ -1 +1 @@", Meta), ("-old", Deleted), ("+new", Inserted)]
        );
        let html = tokens("<a href=\"/x\">&amp;</a><!-- c -->", CodeLanguage::Html);
        assert_eq!(
            html,
            [
                ("a", Meta),
                ("href", Type),
                ("\"/x\"", String),
                ("&amp;", Constant),
                ("a", Meta),
                ("<!-- c -->", Comment),
            ]
        );
        let css = tokens(
            ".card { color: #fff; margin: 4px; } @media",
            CodeLanguage::Css,
        );
        assert_eq!(
            css,
            [
                ("card", Type),
                ("color", Meta),
                ("#fff", Number),
                ("margin", Meta),
                ("4px", Number),
                ("@media", Keyword),
            ]
        );
        let sql = tokens("SELECT id FROM t WHERE n > 2 -- note", CodeLanguage::Sql);
        assert_eq!(
            sql,
            [
                ("SELECT", Keyword),
                ("FROM", Keyword),
                ("WHERE", Keyword),
                ("2", Number),
                ("-- note", Comment),
            ]
        );
    }

    #[test]
    fn rust_block_comments_nest_and_c_comments_do_not() {
        let text = "/* outer /* inner */ still */ fn x() {}";
        let rust = code_tokens(text, Some(CodeLanguage::Rust));
        assert_eq!(&text[rust[0].0.clone()], "/* outer /* inner */ still */");
        assert_eq!(rust[0].1, CodeToken::Comment);
        assert_eq!(rust[1].1, CodeToken::Keyword, "fn after the comment");
        // An unclosed nest runs to the end without splitting a char.
        let open = "/* a /* é */";
        let t = code_tokens(open, Some(CodeLanguage::Rust));
        assert_eq!(t[0].0, 0..open.len());
        // C does not nest: the first `*/` closes it.
        let c = code_tokens("/* a /* b */ int x;", Some(CodeLanguage::C));
        assert_eq!(c[0].0, 0.."/* a /* b */".len());
    }
}
