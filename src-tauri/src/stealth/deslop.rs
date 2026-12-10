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

fn normalise_unicode(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{2014}' | '\u{2013}' => '-',
            '\u{2018}' | '\u{2019}' => '\'',
            '\u{201C}' | '\u{201D}' => '"',
            '\u{2026}' => '.',
            '\u{2192}' => '>',
            '\u{00A0}' => ' ',
            '\u{200B}' | '\u{FEFF}' => ' ',
            other => other,
        })
        .collect()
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
    let text = normalise_unicode(s);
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
        out.push(line.replace("**", "").replace("__", "").replace('`', ""));
    }
    out.join("\n")
}

/// What the typer should receive.
pub fn prepare_for_typing(s: &str, prefer_code: bool, flatten_md: bool) -> String {
    let mut t = s.replace("\r\n", "\n").replace('\r', "\n");
    if prefer_code {
        if let Some(code) = extract_code(&t) {
            t = code;
        }
    }
    t = deslop(&t);
    if flatten_md {
        t = strip_prose_markdown(&t);
    }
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
}
