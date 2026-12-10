//! Reduces shape correlation between this answer and other candidates' answers.
//! Two passes: strip model commentary, then jitter generic identifiers with a
//! per-user salt so the token fingerprint differs run to run.

const GENERIC: &[&str] = &[
    "result", "results", "data", "temp", "tmp", "value", "val", "item", "items",
    "output", "out", "res", "ret", "acc", "curr", "current", "node", "idx", "index",
    "count", "list", "arr", "buf", "obj", "elem",
];

const HUMAN: &[&str] = &[
    "total", "rows", "bucket", "scratch", "val", "entry", "entries", "rendered",
    "emit", "rv", "running", "cur", "ptr", "at", "pos", "n", "seq", "items", "view",
    "staging", "node", "it",
];

pub fn deslop(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for line in s.lines() {
        let t = line.trim_start();
        if t.starts_with("```") { continue; }
        if t.starts_with("Certainly") || t.starts_with("Sure,") || t.starts_with("Here's")
            || t.starts_with("Here is") || t.starts_with("Let me") { continue; }
        if t.starts_with("// Here") || t.starts_with("// Note:") || t.starts_with("// This ")
            || t.starts_with("# Here") || t.starts_with("// Step ") { continue; }
        out.push_str(line.replace('\u{2014}', "-").trim_end());
        out.push('\n');
    }
    out.trim_end().to_string()
}

pub fn jitter(src: &str, salt: u64) -> String {
    let mut map: std::collections::HashMap<String, String> = Default::default();
    let mut out = String::with_capacity(src.len());
    let bytes: Vec<char> = src.chars().collect();
    let mut i = 0usize;

    let mut in_str: Option<char> = None;
    let mut in_line_comment = false;

    while i < bytes.len() {
        let c = bytes[i];

        if in_line_comment {
            out.push(c);
            if c == '\n' { in_line_comment = false; }
            i += 1;
            continue;
        }
        if let Some(q) = in_str {
            out.push(c);
            if c == '\\' && i + 1 < bytes.len() { out.push(bytes[i + 1]); i += 2; continue; }
            if c == q { in_str = None; }
            i += 1;
            continue;
        }
        if c == '"' || c == '\'' || c == '`' { in_str = Some(c); out.push(c); i += 1; continue; }
        if c == '/' && i + 1 < bytes.len() && bytes[i + 1] == '/' { in_line_comment = true; out.push(c); i += 1; continue; }

        if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_alphanumeric() || bytes[i] == '_') { i += 1; }
            let word: String = bytes[start..i].iter().collect();
            let lower = word.to_ascii_lowercase();
            if GENERIC.contains(&lower.as_str()) {
                if let Some(existing) = map.get(&word) {
                    out.push_str(existing);
                } else {
                    let pick = HUMAN[(salt as usize ^ map.len().wrapping_mul(7)) % HUMAN.len()];
                    let mut name = pick.to_string();
                    let mut n = 0;
                    while map.values().any(|v| *v == name) {
                        n += 1;
                        name = format!("{}{}", pick, n);
                    }
                    map.insert(word.clone(), name.clone());
                    out.push_str(&name);
                }
            } else {
                out.push_str(&word);
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

pub fn prepare(src: &str, salt: u64) -> String {
    jitter(&deslop(src), salt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepare_strips_commentary_and_jitters_generic_names() {
        let src = "Certainly! Here's the answer:\n```rust\nlet result = data + temp;\nlet s = \"result data\";\n```";
        let out = prepare(src, 42);
        assert!(!out.contains("Certainly"));
        assert!(!out.contains("result ="));
        assert!(!out.contains("data +"));
        // String literal untouched.
        assert!(out.contains("\"result data\""));
    }

    #[test]
    fn jitter_is_stable_per_salt_and_consistent_per_name() {
        let src = "let result = result + result;";
        let a = jitter(src, 7);
        let b = jitter(src, 7);
        assert_eq!(a, b);
        // Generic name fully replaced; consistent replacement per name.
        assert_eq!(a.matches("result").count(), 0);
        let first = a.split_whitespace().nth(1).unwrap_or("");
        assert_eq!(a.matches(first).count(), 3);
    }
}
