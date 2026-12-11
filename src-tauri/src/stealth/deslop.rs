//! Strip LLM artefacts and hand back the code, not the commentary.
//!
//! Fence-aware: inside a fence only whole-line preamble stubs are removed, so
//! `# Heading` and `// This ...` survive. Outside a fence, preamble sentences,
//! prose bullets and markdown emphasis are stripped.

const PREAMBLE: &[&str] = &[
    "certainly", "sure,", "sure!", "of course", "here's", "here is", "here you go",
    "let me", "i'll ", "i will ", "this should", "this will", "this does",
    "hope this helps", "keep in mind", "key points", "in summary", "to summarize",
    "output:", "result:", "note that", "quick note", "short answer",
];

/// Fold typographic Unicode to the ASCII a human actually types. Must run
/// first: a curly quote typed as a VK is fine, but the character itself still
/// reads as machine output in the submitted answer.
pub fn fold_unicode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\u{2018}' | '\u{2019}' | '\u{201B}' | '\u{2032}' => out.push('\''),
            '\u{201C}' | '\u{201D}' | '\u{201F}' | '\u{2033}' => out.push('"'),
            '\u{2013}' | '\u{2014}' | '\u{2212}' => out.push('-'),
            '\u{2026}' => out.push_str("..."),
            '\u{00A0}' | '\u{2007}' | '\u{202F}' => out.push(' '),
            '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' => {}
            '\u{2192}' => out.push_str("->"),
            '\u{21D2}' => out.push_str("=>"),
            '\u{2264}' => out.push_str("<="),
            '\u{2265}' => out.push_str(">="),
            '\u{2260}' => out.push_str("!="),
            '\u{00D7}' => out.push('x'),
            '\u{2022}' | '\u{00B7}' => out.push('-'),
            other => out.push(other),
        }
    }
    out
}

/// Remove an ASCII phrase case-insensitively (plus one trailing space).
/// `to_ascii_lowercase` preserves byte indices, and the needle is ASCII, so
/// match ranges are always char boundaries in the original.
fn remove_phrase_ci(s: &str, phrase: &str) -> String {
    let needle = phrase.to_ascii_lowercase();
    let mut out = s.to_string();
    loop {
        let hay = out.to_ascii_lowercase();
        let Some(start) = hay.find(&needle) else {
            return out;
        };
        let mut end = start + needle.len();
        if out[end..].starts_with(' ') {
            end += 1;
        }
        out.replace_range(start..end, "");
    }
}

/// Collapse LLM filler openers wherever they occur, not just at line start
/// (the preamble strip in `deslop` only catches whole-line starters).
fn collapse_fillers(s: &str) -> String {
    let mut t = s.to_string();
    for phrase in [
        "It's worth noting that",
        "It's important to note that",
        "It's important to note",
        "Certainly!",
        "Sure,",
    ] {
        t = remove_phrase_ci(&t, phrase);
    }
    t
}

/// Collapse 3+ consecutive newlines to exactly 2 (one blank line).
fn collapse_blank_lines(s: &str) -> String {
    let mut t = s.to_string();
    while t.contains("\n\n\n") {
        t = t.replace("\n\n\n", "\n\n");
    }
    t
}

/// Strip a Markdown heading's leading hashes ("## Foo" -> "Foo"). Only an
/// ATX heading shape counts (1-6 `#` followed by space/tab or end of line),
/// so `#include <x.h>` survives untouched.
fn strip_heading_hashes(line: &str) -> String {
    let t = line.trim_start();
    let hashes = t.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) {
        let rest = &t[hashes..];
        if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
            return rest.trim_start().to_string();
        }
    }
    line.to_string()
}

fn is_preamble(line: &str) -> bool {
    let l = line.trim_start().to_ascii_lowercase();
    PREAMBLE.iter().any(|p| l.starts_with(p))
}

/// Largest fenced block, if the text is fenced at all.
pub fn extract_code(s: &str) -> Option<String> {
    let mut best: Option<String> = None;
    let mut cur: Option<String> = None;
    for line in s.lines() {
        let t = line.trim_start();
        if t.starts_with("```") {
            match cur.take() {
                None => cur = Some(String::new()),
                Some(buf) => {
                    if best.as_ref().is_none_or(|b: &String| buf.len() > b.len()) {
                        best = Some(buf);
                    }
                }
            }
            continue;
        }
        if let Some(buf) = cur.as_mut() {
            buf.push_str(line);
            buf.push('\n');
        }
    }
    best.map(|b| b.trim_end().to_string())
        .filter(|b| !b.trim().is_empty())
}

/// Line-level clean. `in_code` suppresses prose-only rules.
pub fn deslop(s: &str) -> String {
    let text = fold_unicode(s);
    let mut out: Vec<String> = Vec::new();
    let mut in_fence = false;

    for line in text.lines() {
        let t = line.trim_start();
        if t.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        let trimmed = line.trim_end();
        if trimmed.trim().is_empty() {
            if out.last().is_none_or(|l: &String| !l.trim().is_empty()) {
                out.push(String::new());
            }
            continue;
        }
        if !in_fence {
            if is_preamble(trimmed) {
                continue;
            }
            let mut l = trimmed.trim_start().to_string();
            if let Some(rest) = l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")) {
                l = rest.to_string();
            }
            out.push(l);
        } else {
            out.push(trimmed.to_string());
        }
    }

    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out.join("\n")
}

/// Last-resort markdown flattening for prose answers only.
pub fn strip_prose_markdown(s: &str) -> String {
    let mut out = Vec::new();
    let mut in_fence = false;
    for line in s.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            out.push(line.to_string());
            continue;
        }
        if in_fence {
            out.push(line.to_string());
            continue;
        }
        // Drop **/__ emphasis markers, unwrap single-backtick inline code,
        // and strip leading heading hashes.
        let l = line
            .replace("**", "")
            .replace("__", "")
            .replace('`', "");
        out.push(strip_heading_hashes(&l));
    }
    out.join("\n")
}

/// Strip the tells an LLM reviewer keys on. Structure only — never rewrites
/// meaning. Prose fields only: callers must skip this when the answer is code
/// (`prepare_for_typing` does exactly that for extracted code blocks).
pub fn humanise(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for line in s.lines() {
        let t = line.trim_start();
        let indent = &line[..line.len() - t.len()];
        // Markdown emphasis and heading marks in a plain field. ATX-aware via
        // `strip_heading_hashes`, so `#include <x.h>` lines survive.
        let t = strip_heading_hashes(t);
        let t = t.replace("**", "").replace("__", "");
        // Bullet glyphs to nothing; the line's own indent is kept.
        let t = if let Some(r) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            r.to_string()
        } else {
            t
        };
        // Single-backtick inline code.
        let t = if t.matches('`').count() == 2 {
            t.replace('`', "")
        } else {
            t
        };
        out.push_str(indent);
        out.push_str(&t);
        out.push('\n');
    }

    // Preamble openers at the very start of the answer.
    let mut s = out;
    for p in [
        "Certainly! ",
        "Sure! ",
        "Sure, ",
        "Absolutely! ",
        "Of course! ",
        "Great question! ",
    ] {
        if let Some(r) = s.strip_prefix(p) {
            s = r.to_string();
            break;
        }
    }
    // Hedge openers mid-answer.
    s.replace("It's worth noting that ", "")
        .replace("It is worth noting that ", "")
        .replace("It's important to note that ", "")
        .replace("In today's fast-paced world, ", "")
        // Em-dash to a spaced hyphen only when it was used as punctuation.
        // (`fold_unicode` has usually already folded these to `-`.)
        .replace(" — ", " - ")
        .replace("—", "-")
}

/// What the typer should receive.
///
/// Order: `fold_unicode` first and unconditionally, then (code extraction),
/// the fence-aware preamble strip in `deslop`, markdown flattening
/// (`**`/`__`, heading hashes, inline backticks), filler-phrase collapse,
/// prose `humanise` (skipped for extracted code), 3+ newlines collapsed to 2,
/// and trailing whitespace trimmed per line.
pub fn prepare_for_typing(s: &str, prefer_code: bool, flatten_md: bool) -> String {
    let mut t = fold_unicode(&s.replace("\r\n", "\n").replace('\r', "\n"));
    let mut extracted_code = false;
    if prefer_code {
        if let Some(code) = extract_code(&t) {
            extracted_code = true;
            t = code;
        }
    }
    t = deslop(&t);
    if flatten_md {
        t = strip_prose_markdown(&t);
    }
    t = collapse_fillers(&t);
    if flatten_md && !extracted_code {
        t = humanise(&t);
    }
    t = collapse_blank_lines(&t);
    let t = t
        .lines()
        .map(|l| l.trim_end())
        .collect::<Vec<_>>()
        .join("\n");
    t.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_headings_and_code_comments() {
        let s = "# Title\n\n// This returns the count\nfn n() -> u32 { 1 }";
        let out = deslop(s);
        assert!(out.contains("# Title"));
        assert!(out.contains("// This returns the count"));
    }

    #[test]
    fn drops_preamble_and_fences() {
        let out = deslop("Certainly! Here you go:\n```rust\nlet x = 1;\n```");
        assert!(!out.to_lowercase().contains("certainly"));
        assert!(!out.contains("```"));
        assert!(out.contains("let x = 1;"));
    }

    #[test]
    fn extracts_the_biggest_block_only() {
        let s = "a\n```py\nx=1\n```\nb\n```py\ny=1\nz=2\n```";
        assert_eq!(extract_code(s).unwrap(), "y=1\nz=2");
    }

    #[test]
    fn normalises_typography() {
        assert_eq!(deslop("a\u{2014}b \u{201C}c\u{201D}"), "a-b \"c\"");
    }

    #[test]
    fn prefer_code_skips_prose_entirely() {
        let s = "Here's the fix:\n```js\nconst a = 1;\n```\nLet me know if it works.";
        assert_eq!(prepare_for_typing(s, true, true), "const a = 1;");
    }

    #[test]
    fn fold_unicode_covers_typographic_punctuation() {
        assert_eq!(
            fold_unicode("\u{201C}a\u{201D} \u{2014} b\u{2026} \u{2192} \u{2264}\u{00A0}x\u{200B}y \u{2019}z\u{2018}"),
            "\"a\" - b... -> <= xy 'z'"
        );
    }

    #[test]
    fn prepare_folds_flattens_and_collapses_fillers() {
        let s = "## Heading\n\n\n\nIt\u{2019}s worth noting that use `foo()` here.   \n";
        assert_eq!(
            prepare_for_typing(s, false, true),
            "Heading\n\nuse foo() here."
        );
    }

    #[test]
    fn humanise_strips_prose_tells() {
        let s = "Certainly! Use **bold** and `code` here.\n- first point\nIt's worth noting that em \u{2014} dash";
        assert_eq!(
            humanise(s).trim_end(),
            "Use bold and code here.\nfirst point\nem - dash"
        );
    }

    #[test]
    fn humanise_leaves_preprocessor_lines_alone() {
        assert_eq!(humanise("#include <stdio.h>").trim_end(), "#include <stdio.h>");
    }

    #[test]
    fn heading_strip_leaves_preprocessor_lines_alone_when_flattening() {
        assert_eq!(
            prepare_for_typing("#include <stdio.h>", false, true),
            "#include <stdio.h>"
        );
    }
}
