//! Strip stock LLM preamble/fence artefacts before text is typed or pasted.

pub fn deslop(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for line in s.lines() {
        let t = line.trim_start();
        if t.starts_with("```") { continue; }
        if t.starts_with("// Here") || t.starts_with("// Note:")
            || t.starts_with("// This ") || t.starts_with("# Here") { continue; }
        if t.starts_with("Certainly") || t.starts_with("Sure,") { continue; }
        out.push_str(line.replace('\u{2014}', "-").trim_end());
        out.push('\n');
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::deslop;

    #[test]
    fn strips_preamble_and_fences() {
        let s = "Certainly! Here you go:\n```rust\nlet x = 1;\n```";
        let out = deslop(s);
        assert!(!out.contains("Certainly"));
        assert!(!out.contains("```"));
        assert!(out.contains("let x = 1;"));
    }

    #[test]
    fn normalises_em_dash() {
        assert_eq!(deslop("a\u{2014}b"), "a-b");
    }
}
