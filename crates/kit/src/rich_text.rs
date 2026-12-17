//! The Markdown a composer sends, read into styled lines and written back,
//! for both apps' rich composers. Anything it does not read stays as typed,
//! so `write(&parse(text)) == text` for the Markdown it writes and for plain
//! text, except that `\r\n` and `\r` are written as `\n`, `• `, `* `, and
//! `+ ` bullets as `- `, and an indented fence without its indent.
use serde::{Deserialize, Serialize};

/// Inline styles, as bits.
pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const STRIKE: u8 = 4;
pub const CODE: u8 = 8;

/// A stretch of a line in one style, a link's when `link` is set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    pub text: String,
    pub style: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

impl Run {
    fn new(text: impl Into<String>, style: u8, link: Option<&str>) -> Run {
        Run {
            text: text.into(),
            style,
            link: link.map(str::to_owned),
        }
    }
}

/// What a whole line is: plain, a quote, a bulleted item, or a line of a code block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Block {
    #[default]
    Plain,
    Quote,
    Bullet,
    Code,
}

/// One line of a composer's text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Paragraph {
    pub block: Block,
    pub runs: Vec<Run>,
    /// The first line of a code block keeps its fence's language, empty for
    /// none: a code line without one continues the block above.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fence: Option<String>,
}

impl Paragraph {
    fn new(block: Block, runs: Vec<Run>) -> Paragraph {
        Paragraph {
            block,
            runs,
            fence: None,
        }
    }

    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

// MARK: Reading

/// The language a code fence names, empty for none, when `line` is one;
/// a fence may be indented.
fn fence_of(line: &str) -> Option<&str> {
    line.trim_start().strip_prefix("```")
}

/// Markdown as lines: fenced code (an unclosed fence is only text), `> `
/// quotes, `- `, `* `, `+ `, and `• ` bullets, and plain lines; `\r\n` and `\r` end lines too.
pub fn parse(markdown: &str) -> Vec<Paragraph> {
    let markdown = markdown.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = markdown.split('\n').collect();
    let fences = lines.iter().filter(|l| fence_of(l).is_some()).count();
    let mut fences_left = fences - fences % 2;
    let mut out = Vec::new();
    let mut in_code = false;
    let mut fence: Option<String> = None;
    for line in lines {
        if let Some(language) = fence_of(line)
            && fences_left > 0
        {
            fences_left -= 1;
            if in_code {
                in_code = false;
                // An empty block keeps one empty line.
                if let Some(language) = fence.take() {
                    out.push(Paragraph {
                        block: Block::Code,
                        runs: vec![],
                        fence: Some(language),
                    });
                }
            } else {
                in_code = true;
                fence = Some(language.to_owned());
            }
            continue;
        }
        if in_code {
            let runs = if line.is_empty() {
                vec![]
            } else {
                vec![Run::new(line, 0, None)]
            };
            out.push(Paragraph {
                block: Block::Code,
                runs,
                fence: fence.take(),
            });
            continue;
        }
        if let Some(rest) = line.strip_prefix("> ") {
            out.push(Paragraph::new(Block::Quote, inline(rest)));
        } else if line == ">" {
            out.push(Paragraph::new(Block::Quote, vec![]));
        } else if let Some(rest) = ["- ", "* ", "+ ", "• "]
            .iter()
            .find_map(|bullet| line.strip_prefix(bullet))
        {
            out.push(Paragraph::new(Block::Bullet, inline(rest)));
        } else {
            out.push(Paragraph::new(Block::Plain, inline(line)));
        }
    }
    if out.is_empty() {
        out.push(Paragraph::new(Block::Plain, vec![]));
    }
    out
}

/// One line's inline Markdown: code spans, links, bold, italic, and strikethrough.
pub fn inline(text: &str) -> Vec<Run> {
    let chars: Vec<char> = text.chars().collect();
    merge(read(&chars, 0, None))
}

fn word(c: Option<char>) -> bool {
    c.is_some_and(char::is_alphanumeric)
}

fn read(chars: &[char], style: u8, link: Option<&str>) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut plain = String::new();
    let flush = |plain: &mut String, runs: &mut Vec<Run>| {
        if !plain.is_empty() {
            runs.push(Run::new(std::mem::take(plain), style, link));
        }
    };
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            // An escape stays as written, and its character starts nothing.
            plain.push(c);
            plain.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if c == '`'
            && let Some((end, ticks)) = code_span(chars, i)
        {
            flush(&mut plain, &mut runs);
            let mut inner: String = chars[i + ticks..end].iter().collect();
            if ticks > 1 && inner.len() >= 2 && inner.starts_with(' ') && inner.ends_with(' ') {
                inner = inner[1..inner.len() - 1].to_owned();
            }
            runs.push(Run::new(inner, style | CODE, link));
            i = end + ticks;
            continue;
        }
        if c == '['
            && link.is_none()
            && let Some((text_end, url_end)) = link_span(chars, i)
        {
            flush(&mut plain, &mut runs);
            let url: String = chars[text_end + 2..url_end].iter().collect();
            let inner = read(&chars[i + 1..text_end], style, Some(&url));
            if inner.is_empty() {
                runs.push(Run::new(url.clone(), style, Some(&url)));
            } else {
                runs.extend(inner);
            }
            i = url_end + 1;
            continue;
        }
        if let Some((delimiter, added)) = emphasis(chars, i)
            && let Some(end) = closing(&delimiter, chars, i + delimiter.len())
        {
            flush(&mut plain, &mut runs);
            runs.extend(read(&chars[i + delimiter.len()..end], style | added, link));
            i = end + delimiter.len();
            continue;
        }
        plain.push(c);
        i += 1;
    }
    flush(&mut plain, &mut runs);
    runs
}

/// The delimiter that may open emphasis at `i`, and the style it adds.
fn emphasis(chars: &[char], i: usize) -> Option<(Vec<char>, u8)> {
    let c = chars[i];
    if !matches!(c, '*' | '_' | '~') {
        return None;
    }
    let double = chars.get(i + 1) == Some(&c);
    let (delimiter, style) = match (c, double) {
        ('~', true) => (vec!['~', '~'], STRIKE),
        ('~', false) => return None,
        (_, true) => (vec![c, c], BOLD),
        _ => (vec![c], ITALIC),
    };
    let after = chars.get(i + delimiter.len())?;
    if after.is_whitespace() {
        return None;
    }
    // `_` inside a word is a word's, as in snake_case.
    if c == '_' && i > 0 && word(Some(chars[i - 1])) {
        return None;
    }
    Some((delimiter, style))
}

/// Where `delimiter` closes, after at least one character, skipping code
/// spans, escapes, and a longer run of the same character.
fn closing(delimiter: &[char], chars: &[char], start: usize) -> Option<usize> {
    let mut j = start + 1;
    let mark = delimiter[0];
    while j + delimiter.len() <= chars.len() {
        let c = chars[j];
        if c == '\\' {
            j += 2;
            continue;
        }
        if c == '`'
            && let Some((end, ticks)) = code_span(chars, j)
        {
            j = end + ticks;
            continue;
        }
        if c == mark {
            let mut run = 0;
            while j + run < chars.len() && chars[j + run] == mark {
                run += 1;
            }
            if run == delimiter.len() || (run > delimiter.len() && delimiter.len() == 2 && run == 3)
            {
                // `***` closing bold inside italic, or italic inside bold: the bold's two come last.
                let at = if run == delimiter.len() {
                    j
                } else {
                    j + run - delimiter.len()
                };
                let before = chars[at - 1];
                let after = chars.get(at + delimiter.len()).copied();
                let flanking = !before.is_whitespace() && !(mark == '_' && word(after));
                if flanking && at > start {
                    return Some(at);
                }
            }
            j += run;
            continue;
        }
        j += 1;
    }
    None
}

/// A code span opening at `i`: where its closing backticks start, and how many.
fn code_span(chars: &[char], i: usize) -> Option<(usize, usize)> {
    let mut ticks = 0;
    while i + ticks < chars.len() && chars[i + ticks] == '`' {
        ticks += 1;
    }
    let mut j = i + ticks;
    while j < chars.len() {
        if chars[j] == '`' {
            let mut run = 0;
            while j + run < chars.len() && chars[j + run] == '`' {
                run += 1;
            }
            if run == ticks {
                return (j > i + ticks).then_some((j, ticks));
            }
            j += run;
        } else {
            j += 1;
        }
    }
    None
}

/// `[text](url)` at `i`: where the text ends (its `]`) and where the URL ends (its `)`).
fn link_span(chars: &[char], i: usize) -> Option<(usize, usize)> {
    let mut depth = 0;
    let mut j = i;
    while j < chars.len() {
        if chars[j] == '\\' {
            j += 2;
            continue;
        }
        if chars[j] == '[' {
            depth += 1;
        }
        if chars[j] == ']' {
            depth -= 1;
            if depth == 0 {
                break;
            }
        }
        j += 1;
    }
    if chars.get(j + 1) != Some(&'(') {
        return None;
    }
    let mut k = j + 2;
    while k < chars.len() && chars[k] != ')' && !chars[k].is_whitespace() {
        k += 1;
    }
    (k < chars.len() && chars[k] == ')' && k > j + 2).then_some((j, k))
}

// MARK: Writing

/// Lines as Markdown: code lines in a row are one fenced block, a line with a
/// fence starts another.
pub fn write(paragraphs: &[Paragraph]) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut index = 0;
    while index < paragraphs.len() {
        let paragraph = &paragraphs[index];
        if paragraph.block == Block::Code {
            lines.push(format!("```{}", paragraph.fence.as_deref().unwrap_or("")));
            lines.push(paragraph.text());
            index += 1;
            while index < paragraphs.len()
                && paragraphs[index].block == Block::Code
                && paragraphs[index].fence.is_none()
            {
                lines.push(paragraphs[index].text());
                index += 1;
            }
            lines.push("```".to_owned());
            continue;
        }
        let body = inline_markdown(&paragraph.runs);
        lines.push(match paragraph.block {
            Block::Quote if body.is_empty() => ">".to_owned(),
            Block::Quote => format!("> {body}"),
            Block::Bullet => format!("- {body}"),
            Block::Plain | Block::Code => body,
        });
        index += 1;
    }
    lines.join("\n")
}

/// One line's runs as inline Markdown.
pub fn inline_markdown(runs: &[Run]) -> String {
    let runs = merge(peeled(runs));
    let mut out = String::new();
    let mut index = 0;
    while index < runs.len() {
        let link = runs[index].link.clone();
        let mut end = index;
        while end < runs.len() && runs[end].link == link {
            end += 1;
        }
        match link {
            None => {
                let before = out.chars().last();
                out += &styled(&runs[index..end], before);
            }
            Some(link) => {
                out += &format!("[{}]({link})", styled(&runs[index..end], None));
            }
        }
        index = end;
    }
    out
}

/// Runs with markers: styles open in a fixed order and close innermost first.
fn styled(runs: &[Run], before: Option<char>) -> String {
    let order = [BOLD, ITALIC, STRIKE];
    let mut out = String::new();
    let mut open: Vec<(u8, &'static str)> = Vec::new();
    let mut previous = before;
    for (index, run) in runs.iter().enumerate() {
        let wanted = run.style & !CODE;
        // Close what this run does not have, and what was opened after it.
        if let Some(keep) = open.iter().position(|(style, _)| wanted & style == 0) {
            for (_, marker) in open[keep..].iter().rev() {
                out += marker;
            }
            open.truncate(keep);
        }
        for style in order {
            if wanted & style != 0 && !open.iter().any(|(s, _)| *s == style) {
                let next = runs[index..]
                    .iter()
                    .find(|r| r.style & style == 0)
                    .and_then(|r| r.text.chars().next());
                let marker = marker(style, previous, next);
                out += marker;
                open.push((style, marker));
            }
        }
        if run.style & CODE != 0 {
            out += &code(&run.text);
        } else {
            out += &run.text;
        }
        previous = out.chars().last();
    }
    for (_, marker) in open.iter().rev() {
        out += marker;
    }
    out
}

/// Italic is `_`, but `*` against a letter, where `_` would read as part of a word.
fn marker(style: u8, previous: Option<char>, next: Option<char>) -> &'static str {
    match style {
        BOLD => "**",
        STRIKE => "~~",
        _ if word(previous) || word(next) => "*",
        _ => "_",
    }
}

fn code(text: &str) -> String {
    if !text.contains('`') {
        return format!("`{text}`");
    }
    let (mut longest, mut run) = (0, 0);
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let ticks = "`".repeat(longest + 1);
    format!("{ticks} {text} {ticks}")
}

/// Spaces at a styled span's ends move outside it: `**bold **` is not bold
/// in Markdown. A space keeps the styles its neighbour on that side shares.
fn peeled(runs: &[Run]) -> Vec<Run> {
    let runs = merge(runs.to_vec());
    let mut out = Vec::new();
    for (index, run) in runs.iter().enumerate() {
        if run.style & !CODE == 0 || run.style & CODE != 0 {
            out.push(run.clone());
            continue;
        }
        let before = if index > 0 {
            runs[index - 1].style & !CODE
        } else {
            0
        };
        let after = runs.get(index + 1).map_or(0, |r| r.style & !CODE);
        let text = &run.text;
        let rest = text.trim_start_matches(char::is_whitespace);
        let leading = &text[..text.len() - rest.len()];
        let middle = rest.trim_end_matches(char::is_whitespace);
        let trailing = &rest[middle.len()..];
        let link = run.link.as_deref();
        if !leading.is_empty() {
            out.push(Run::new(leading, run.style & before, link));
        }
        if !middle.is_empty() {
            out.push(Run::new(middle, run.style, link));
        }
        if !trailing.is_empty() {
            out.push(Run::new(trailing, run.style & after, link));
        }
    }
    out
}

/// Neighbouring runs in the same style and link become one; empty ones go.
pub fn merge(runs: Vec<Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.style == run.style && last.link == run.link => {
                last.text += &run.text
            }
            _ => out.push(run),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// Every case in `fixtures/kit/rich_text.json`: Markdown, the lines it
    /// reads as, and what writing them gives (the Markdown itself unless `written`).
    #[test]
    fn every_case_reads_and_writes() {
        let path = std::path::Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("../../fixtures/kit/rich_text.json");
        let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut wrong = Vec::new();
        for case in fixture["cases"].as_array().unwrap() {
            let markdown = case["markdown"].as_str().unwrap();
            let lines = parse(markdown);
            if let Some(want) = case.get("lines") {
                let got = serde_json::to_value(&lines).unwrap();
                if got != *want {
                    wrong.push(format!("{markdown:?} reads\n  want: {want}\n  got:  {got}"));
                }
            }
            let written = write(&lines);
            let want = case["written"].as_str().unwrap_or(markdown);
            if written != want {
                wrong.push(format!("{markdown:?} writes {written:?}, not {want:?}"));
            }
        }
        for case in fixture["writes"].as_array().unwrap() {
            let lines: Vec<Paragraph> = serde_json::from_value(case["lines"].clone()).unwrap();
            let want = case["markdown"].as_str().unwrap();
            let got = write(&lines);
            if got != want {
                wrong.push(format!("{} writes {got:?}, not {want:?}", case["lines"]));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} cases differ:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }
}
