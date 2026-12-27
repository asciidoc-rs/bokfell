//! Build-time syntax highlighting (PLAN.md §7: `syntect`, no client-side
//! highlighter) for the source blocks on pages and the test sources the
//! coverage overlay inlines.
//!
//! Output is class-based HTML (`<span class="keyword …">`) so the
//! stylesheet's token palette follows the light/dark scheme. No token span
//! crosses a line, so the overlay can number lines and mark the one
//! carrying a claim.

use std::{borrow::Cow, sync::OnceLock};

use syntect::{
    parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet},
    util::LinesWithEndings,
};

fn syntaxes() -> &'static SyntaxSet {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAXES.get_or_init(SyntaxSet::load_defaults_newlines)
}

/// The grammar for a source block's language, by name or file extension.
fn find_syntax(language: &str) -> Option<&'static SyntaxReference> {
    // Common names that the grammars do not list themselves.
    let token = match language.to_ascii_lowercase().as_str() {
        "shell" => "bash",
        "golang" => "go",
        "csharp" => "cs",
        _ => language,
    };
    syntaxes().find_syntax_by_token(token)
}

/// Highlights Rust source as one HTML fragment per line (no trailing
/// newlines), each fragment self-contained. Source text is escaped; the
/// fragments carry only `<span class="…">` markup. Falls back to escaped
/// plain text if highlighting fails.
pub fn highlight_rust_lines(source: &str) -> Vec<String> {
    let escaped = escape(source);
    find_syntax("rs")
        .and_then(|syntax| highlight_markup(&escaped, syntax))
        .unwrap_or(escaped)
        .lines()
        .map(str::to_string)
        .collect()
}

/// Highlights every source block in a page's rendered contents that names
/// a language with a known grammar. Everything else is returned untouched.
///
/// This reads the `<pre class="highlight"><code class="language-…">` markup
/// that Asciidoctor defines for highlighters. Blocks marked for a
/// client-side highlighter (`source-highlighter` set to `highlight.js` or
/// `prettify`) are left to it.
pub fn highlight_code_blocks(contents: &str) -> Cow<'_, str> {
    const PRE: &str = "<pre class=\"highlight";
    const CODE: &str = "><code class=\"language-";

    let mut out = String::new();
    let mut copied = 0;
    let mut from = 0;

    while let Some(found) = contents[from..].find(PRE) {
        from += found + PRE.len();
        let rest = &contents[from..];

        // `highlight` may be followed by `nowrap`, but not by the rest of
        // a longer name such as `highlightjs`.
        let Some((classes, rest)) = rest.split_once('"') else {
            break;
        };
        if !(classes.is_empty() || classes.starts_with(' ')) {
            continue;
        }
        let Some((language, rest)) = rest
            .strip_prefix(CODE)
            .and_then(|rest| rest.split_once('"'))
        else {
            continue;
        };
        let Some((_, body)) = rest.split_once('>') else {
            break;
        };
        let Some(length) = body.find("</code></pre>") else {
            break;
        };

        let start = contents.len() - body.len();
        let end = start + length;
        from = end;
        if let Some(html) =
            find_syntax(language).and_then(|syntax| highlight_markup(&contents[start..end], syntax))
        {
            out.push_str(&contents[copied..start]);
            out.push_str(&html);
            copied = end;
        }
    }

    if copied == 0 {
        return Cow::Borrowed(contents);
    }
    out.push_str(&contents[copied..]);
    Cow::Owned(out)
}

/// One stretch of a code block's rendered HTML.
enum Piece<'a> {
    /// One character of code, as written in the HTML and decoded.
    Char(&'a str, char),
    /// Markup that is not code: a tag from an inline substitution, or a
    /// whole callout number.
    Markup(&'a str),
}

/// Splits a code block's rendered HTML into code and markup.
fn pieces(html: &str) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    let mut rest = html;
    while let Some(first) = rest.chars().next() {
        let (length, decoded) = match first {
            '<' => (markup_length(rest), None),
            '&' => {
                let (length, c) = decode_reference(rest).unwrap_or((1, '&'));
                (length, Some(c))
            }
            c => (c.len_utf8(), Some(c)),
        };
        let (raw, tail) = rest.split_at(length);
        pieces.push(match decoded {
            Some(c) => Piece::Char(raw, c),
            None => Piece::Markup(raw),
        });
        rest = tail;
    }
    pieces
}

/// The length of the markup `html` starts with: a callout number with its
/// text, which is not code, or else a single tag.
fn markup_length(html: &str) -> usize {
    if html.starts_with("<b class=\"conum\"") || html.starts_with("<i class=\"conum\"") {
        if let Some(end) = html.find("</b>") {
            return end + "</b>".len();
        }
    }

    // A `>` inside a quoted attribute value does not end the tag.
    let mut quote = None;
    for (i, c) in html.char_indices() {
        match (quote, c) {
            (None, '>') => return i + 1,
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), _) if open == c => quote = None,
            _ => {}
        }
    }
    html.len()
}

/// Decodes the character reference `html` starts with, as its length and
/// character. One that is not known stands for some non-ASCII character.
fn decode_reference(html: &str) -> Option<(usize, char)> {
    let end = html.find(';')?;
    let name = &html[1..end];
    let c = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let digits = name.strip_prefix('#').unwrap_or(name);
            if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_alphanumeric()) {
                return None;
            }
            let code = if digits.len() == name.len() {
                None
            } else if let Some(hex) = digits.strip_prefix(['x', 'X']) {
                u32::from_str_radix(hex, 16).ok()
            } else {
                digits.parse().ok()
            };
            code.and_then(char::from_u32)
                .unwrap_or(char::REPLACEMENT_CHARACTER)
        }
    };
    Some((end + 1, c))
}

/// Adds token spans to a code block's rendered HTML, keeping its text and
/// markup exactly as they are. Token spans never cross a tag or a line
/// break, so the result nests correctly. `None` if the grammar fails.
fn highlight_markup(html: &str, syntax: &SyntaxReference) -> Option<String> {
    let pieces = pieces(html);
    let code: String = pieces
        .iter()
        .filter_map(|piece| match piece {
            Piece::Char(_, c) => Some(*c),
            Piece::Markup(_) => None,
        })
        .collect();
    let mut tokens = tokens(&code, syntax)?.into_iter().peekable();

    let mut out = String::with_capacity(html.len() * 2);
    let mut open: Vec<String> = Vec::new();
    let mut wanted: Vec<String> = Vec::new();
    let mut position = 0;
    for piece in pieces {
        match piece {
            Piece::Markup(raw) => {
                close_to(&mut out, &mut open, 0);
                out.push_str(raw);
            }
            Piece::Char(raw, c) => {
                while let Some((_, classes)) = tokens.next_if(|(start, _)| *start <= position) {
                    wanted = classes;
                }
                position += c.len_utf8();

                if c == '\n' {
                    close_to(&mut out, &mut open, 0);
                } else if open != wanted {
                    let shared = open.iter().zip(&wanted).take_while(|(a, b)| a == b).count();
                    close_to(&mut out, &mut open, shared);
                    for classes in &wanted[shared..] {
                        out.push_str(&format!("<span class=\"{classes}\">"));
                        open.push(classes.clone());
                    }
                }
                out.push_str(raw);
            }
        }
    }
    close_to(&mut out, &mut open, 0);
    Some(out)
}

/// Closes open spans until only the outermost `depth` are left.
fn close_to(out: &mut String, open: &mut Vec<String>, depth: usize) {
    for _ in depth..open.len() {
        out.push_str("</span>");
    }
    open.truncate(depth);
}

/// Tokenizes code: each byte offset where the styling changes, with the
/// class lists that apply from there, outermost first.
fn tokens(code: &str, syntax: &SyntaxReference) -> Option<Vec<(usize, Vec<String>)>> {
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut tokens = Vec::new();
    let mut line_start = 0;
    for line in LinesWithEndings::from(code) {
        for (offset, op) in state.parse_line(line, syntaxes()).ok()? {
            stack.apply(&op).ok()?;
            let classes = stack.as_slice().iter().filter_map(classes_of).collect();
            tokens.push((line_start + offset, classes));
        }
        line_start += line.len();
    }
    Some(tokens)
}

/// The scope families the stylesheet's token palette styles. Any other
/// scope (the grammar's `meta.*` structure and `punctuation` wrappers,
/// mostly) carries no styling and gets no span, which shrinks the output
/// several-fold.
const STYLED: [&str; 9] = [
    "comment", "keyword", "storage", "string", "constant", "entity", "support", "variable",
    "markup",
];

/// A scope as a class list, without the language it ends in: `None` for a
/// scope the stylesheet never styles.
fn classes_of(scope: &Scope) -> Option<String> {
    let name = scope.build_string();
    let family = name.split('.').next()?;
    if !STYLED.contains(&family) {
        return None;
    }
    let classes = name
        .rsplit_once('.')
        .map_or(name.as_str(), |(rest, _)| rest);
    Some(classes.replace('.', " "))
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_rust_per_line_with_balanced_spans() {
        let lines = highlight_rust_lines(
            "#[test]\nfn t() {\n    verifies!(\"p.adoc\", r#\"multi\nline\"#);\n    let n = 42; // <c>\n}",
        );
        assert_eq!(lines.len(), 6, "{lines:#?}");
        assert!(
            lines[0].contains("class=\"variable annotation\">test<"),
            "{}",
            lines[0]
        );
        assert!(
            lines[1].contains("storage type function\">fn<"),
            "{}",
            lines[1]
        );
        assert!(
            lines[2].contains("support macro\">verifies!<"),
            "{}",
            lines[2]
        );
        assert!(lines[4].contains("constant numeric integer decimal\">42<"));

        // Unstyled structure spans are unwrapped, not just relabeled.
        assert!(!lines[1].contains("meta function"), "{}", lines[1]);
        assert!(!lines[2].contains("punctuation"), "{}", lines[2]);
        assert!(lines[4].contains("&lt;c&gt;"), "{}", lines[4]);

        // Every line is self-contained: as many closes as opens.
        for line in &lines {
            assert_eq!(
                line.matches("<span").count(),
                line.matches("</span>").count(),
                "{line}"
            );
            assert!(!line.contains('\n'));
        }

        // The raw string that spans lines 3–4 keeps its class on line 4.
        assert!(
            lines[3].contains("string quoted double raw\""),
            "{}",
            lines[3]
        );
    }

    #[test]
    fn rust_lines_escape_markup_and_keep_blank_lines() {
        assert_eq!(
            highlight_rust_lines("a < b\n\nc"),
            ["a <span class=\"keyword operator\">&lt;</span> b", "", "c"]
        );
        assert_eq!(highlight_rust_lines(""), Vec::<String>::new());
    }

    /// A source block the way `asciidoc-html5` renders it.
    fn block(language: &str, code: &str) -> String {
        format!(
            "<p>Before</p><pre class=\"highlight\"><code class=\"language-{language}\" \
             data-lang=\"{language}\">{code}</code></pre><p>After</p>"
        )
    }

    /// The text of an HTML fragment, with its tags removed.
    fn without_tags(html: &str) -> String {
        pieces(html)
            .iter()
            .filter_map(|piece| match piece {
                Piece::Char(raw, _) => Some(*raw),
                Piece::Markup(_) => None,
            })
            .collect()
    }

    #[test]
    fn known_languages_are_highlighted() {
        for (language, code, expected) in [
            ("rust", "let x = 1;", "storage type\">let<"),
            ("sh", "cargo install bokfell", "variable function\">cargo<"),
            ("shell", "# note", "comment line number-sign\"># note<"),
            ("yaml", "site: x", "entity name tag\">site<"),
            ("diff", "+new\n", "markup inserted\">+new<"),
        ] {
            let source = block(language, code);
            let html = highlight_code_blocks(&source);
            assert!(html.contains(expected), "{html}");
            assert_eq!(without_tags(&html), without_tags(&source));
        }
    }

    #[test]
    fn nowrap_and_every_block_on_the_page_are_highlighted() {
        let nowrap = block("rust", "fn f() {}").replace("highlight\"", "highlight nowrap\"");
        let html = format!("{nowrap}{}{nowrap}", block("nope", "fn f() {}"));
        let html = highlight_code_blocks(&html);
        assert_eq!(html.matches("storage type function").count(), 2, "{html}");
        assert_eq!(html.matches("<p>After</p>").count(), 3);
    }

    #[test]
    fn other_blocks_are_untouched() {
        let hljs = block("rust", "fn f() {}")
            .replace("\"highlight\"", "\"highlightjs highlight\"")
            .replace("-rust\"", "-rust hljs\"");
        for html in [
            block("no-such-language", "let x = 1;"),
            block("text", "let x = 1;"),
            "<pre class=\"highlight\"><code>let x = 1;</code></pre>".to_string(),
            "<pre>let x = 1;</pre>".to_string(),
            "<pre class=\"highlight\"><code class=\"language-rust\">let".to_string(),
            hljs,
        ] {
            assert_eq!(highlight_code_blocks(&html), html);
        }
    }

    #[test]
    fn callout_numbers_are_kept_and_not_highlighted() {
        // The number would otherwise read as code, and the comment that
        // hides it from the compiler must not style it.
        for conum in [
            "<b class=\"conum\">(1)</b>",
            "<i class=\"conum\" data-value=\"1\"></i><b>(1)</b>",
        ] {
            let html = highlight_code_blocks(&block("rust", &format!("f(); // {conum}\nlet x;")))
                .into_owned();
            let comment = format!("<span class=\"comment line double-slash\">// </span>{conum}\n");
            assert!(html.contains(&comment), "{html}");
            assert!(html.contains("storage type\">let<"), "{html}");
        }
    }

    #[test]
    fn substituted_markup_is_kept_and_nests() {
        // `subs=+quotes` and `+macros` put tags in the middle of tokens.
        let html = highlight_markup(
            "\"a <strong>b\"</strong> <a href=\"x>y\">1</a>",
            find_syntax("rust").unwrap(),
        )
        .unwrap();
        assert_eq!(
            html,
            "<span class=\"string quoted double\">\"a </span><strong>\
             <span class=\"string quoted double\">b\"</span></strong> <a href=\"x>y\">\
             <span class=\"constant numeric integer decimal\">1</span></a>"
        );
    }

    #[test]
    fn character_references_are_read_but_not_rewritten() {
        assert_eq!(decode_reference("&lt;x"), Some((4, '<')));
        assert_eq!(decode_reference("&#39;"), Some((5, '\'')));
        assert_eq!(decode_reference("&#x2014;"), Some((8, '\u{2014}')));
        assert_eq!(
            decode_reference("&hellip;"),
            Some((8, char::REPLACEMENT_CHARACTER))
        );
        assert_eq!(decode_reference("& b;"), None);
        assert_eq!(decode_reference("&"), None);

        let code = "// &hellip;&#8217;\u{e9} &amp;&amp; & b;\nf(&amp;x)";
        let html = highlight_markup(code, find_syntax("rust").unwrap()).unwrap();
        assert_eq!(without_tags(&html), code);
    }
}
