//! Light coloring of a Markdown code block for both apps: keywords, strings,
//! numbers, type names and line comments, as runs of text. The runs join back
//! to the code exactly.
use serde::Serialize;

/// What a run of code is, for its color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum CodeKind {
    Plain,
    Keyword,
    String,
    Number,
    Type,
    Comment,
}

/// One run of code in one color.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct CodeToken {
    pub text: String,
    pub kind: CodeKind,
}

const KEYWORDS: &[&str] = &[
    "fn",
    "let",
    "mut",
    "pub",
    "impl",
    "struct",
    "enum",
    "match",
    "if",
    "else",
    "for",
    "while",
    "loop",
    "return",
    "use",
    "mod",
    "trait",
    "const",
    "static",
    "async",
    "await",
    "func",
    "var",
    "class",
    "import",
    "def",
    "self",
    "Self",
    "true",
    "false",
    "nil",
    "None",
    "Some",
    "Ok",
    "Err",
    "in",
    "where",
    "type",
    "function",
    "export",
    "interface",
    "extends",
    "new",
    "try",
    "catch",
    "throw",
    "guard",
    "case",
    "switch",
    "break",
    "continue",
    "package",
    "from",
    "as",
    "do",
    "then",
    "fi",
    "echo",
];

/// Languages whose line comments start with `#`; the rest use `//`.
const HASH_COMMENTS: &[&str] = &[
    "python", "py", "sh", "bash", "fish", "zsh", "toml", "yaml", "yml", "ruby",
];

/// Code this long or longer is shown plain.
pub const LIMIT: usize = 20_000;

/// The code's runs. A line comment starts at the first marker with no `"`
/// before it; a string opens at `"` or a backtick, or at `'` outside a word
/// (so "don't" is not one), and closes at its quote unless escaped, or at the
/// line's end.
pub fn highlight(code: &str, language: Option<&str>) -> Vec<CodeToken> {
    let mut out = Out(Vec::new());
    if code.chars().nth(LIMIT - 1).is_some() {
        out.push(code, CodeKind::Plain);
        return out.0;
    }
    let comment = if language.is_some_and(|l| HASH_COMMENTS.contains(&l)) {
        "#"
    } else {
        "//"
    };
    for (index, line) in code.split('\n').enumerate() {
        if index > 0 {
            out.push("\n", CodeKind::Plain);
        }
        match line.find(comment).filter(|&at| !line[..at].contains('"')) {
            Some(at) => {
                tokens(&line[..at], &mut out);
                out.push(&line[at..], CodeKind::Comment);
            }
            None => tokens(line, &mut out),
        }
    }
    out.0
}

struct Out(Vec<CodeToken>);

impl Out {
    fn push(&mut self, text: &str, kind: CodeKind) {
        if text.is_empty() {
            return;
        }
        match self.0.last_mut() {
            Some(last) if last.kind == kind && kind == CodeKind::Plain => last.text.push_str(text),
            _ => self.0.push(CodeToken {
                text: text.to_owned(),
                kind,
            }),
        }
    }
}

fn word_kind(word: &str) -> CodeKind {
    let first = word.chars().next().unwrap_or(' ');
    if KEYWORDS.contains(&word) {
        CodeKind::Keyword
    } else if first.is_numeric() {
        CodeKind::Number
    } else if first.is_uppercase() {
        CodeKind::Type
    } else {
        CodeKind::Plain
    }
}

fn tokens(line: &str, out: &mut Out) {
    let mut word = 0..0;
    let mut string: Option<(usize, char)> = None;
    let mut escaped = false;
    let flush = |word: &mut std::ops::Range<usize>, out: &mut Out| {
        if word.start < word.end {
            let text = &line[word.clone()];
            out.push(text, word_kind(text));
        }
        *word = word.end..word.end;
    };
    for (at, c) in line.char_indices() {
        let next = at + c.len_utf8();
        if let Some((start, quote)) = string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == quote {
                out.push(&line[start..next], CodeKind::String);
                string = None;
                word = next..next;
            }
        } else if c == '"' || c == '`' || (c == '\'' && word.start == word.end) {
            flush(&mut word, out);
            string = Some((at, c));
        } else if c.is_alphanumeric() || c == '_' {
            if word.start == word.end {
                word = at..next;
            } else {
                word.end = next;
            }
        } else {
            flush(&mut word, out);
            out.push(&line[at..next], CodeKind::Plain);
            word = next..next;
        }
    }
    flush(&mut word, out);
    match string {
        // A backtick left open is a backtick: what follows it is code.
        Some((start, '`')) => {
            out.push("`", CodeKind::Plain);
            tokens(&line[start + 1..], out);
        }
        Some((start, _)) => out.push(&line[start..], CodeKind::String),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// Every case in `fixtures/kit/highlight.json`: code, its language, and its
    /// runs as `[kind, text]`.
    #[test]
    fn every_case_colors_as_listed() {
        let path = std::path::Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("../../fixtures/kit/highlight.json");
        let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut wrong = Vec::new();
        for case in fixture["cases"].as_array().unwrap() {
            let code = case["code"].as_str().unwrap();
            let tokens = highlight(code, case["language"].as_str());
            assert_eq!(
                tokens.iter().map(|t| t.text.as_str()).collect::<String>(),
                code
            );
            let got: Vec<Value> = tokens
                .iter()
                .map(|t| serde_json::json!([t.kind, t.text]))
                .collect();
            if Value::Array(got.clone()) != case["tokens"] {
                wrong.push(format!(
                    "{code:?}\n  want: {}\n  got:  {}",
                    case["tokens"],
                    Value::Array(got)
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} cases differ:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    #[test]
    fn long_code_is_plain() {
        let code = "a".repeat(LIMIT);
        assert_eq!(
            highlight(&code, None),
            vec![CodeToken {
                text: code,
                kind: CodeKind::Plain
            }]
        );
    }
}
