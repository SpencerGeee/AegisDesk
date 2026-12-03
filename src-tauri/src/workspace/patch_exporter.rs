//! Unified diff validation, hunk-header repair and export (FR-A6). Reads the target repo read-only; writes only
//! under %APPDATA%\AegisDesk\patches\. LLM-authored hunks are re-anchored by locating their old-side lines on disk.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Hunk {
    pub old_start: usize,
    pub lines: Vec<(char, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FilePatch {
    pub old_path: String,
    pub new_path: String,
    pub hunks: Vec<Hunk>,
}

fn strip_prefix_path(p: &str) -> String {
    let p = p.split('\t').next().unwrap_or(p).trim();
    p.strip_prefix("a/").or_else(|| p.strip_prefix("b/")).unwrap_or(p).to_string()
}

pub fn parse(text: &str) -> Vec<FilePatch> {
    let mut files: Vec<FilePatch> = vec![];
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some(old) = line.strip_prefix("--- ") {
            let Some(new) = lines.peek().and_then(|l| l.strip_prefix("+++ ")) else { continue };
            let new = new.to_string();
            lines.next();
            files.push(FilePatch { old_path: strip_prefix_path(old), new_path: strip_prefix_path(&new), hunks: vec![] });
        } else if line.starts_with("@@") {
            let Some(f) = files.last_mut() else { continue };
            let old_start = line
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.trim_start_matches('-').split(',').next())
                .and_then(|s| s.parse().ok())
                .unwrap_or(1);
            let mut h = Hunk { old_start, lines: vec![] };
            while let Some(l) = lines.peek() {
                if l.starts_with("@@") || l.starts_with("--- ") || l.starts_with("diff --git") {
                    break;
                }
                let l = lines.next().unwrap_or_default();
                match l.chars().next() {
                    Some(c @ (' ' | '+' | '-' | '\\')) => h.lines.push((c, l[1..].to_string())),
                    None => h.lines.push((' ', String::new())), // blank context line missing its space
                    _ => break,
                }
            }
            f.hunks.push(h);
        }
    }
    files
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationReport {
    pub valid: bool,
    pub normalized_patch: String,
    pub issues: Vec<String>,
    pub files: Vec<String>,
}

fn find_block(file: &[&str], block: &[&str], hint: usize, loose: bool) -> Option<usize> {
    if block.is_empty() {
        return Some(hint.min(file.len()));
    }
    let eq = |a: &str, b: &str| if loose { a.trim() == b.trim() } else { a == b };
    (0..=file.len().saturating_sub(block.len()))
        .filter(|&i| block.iter().enumerate().all(|(j, b)| eq(file[i + j], b)))
        .min_by_key(|&i| i.abs_diff(hint))
}

/// Re-anchor every hunk against the current on-disk file and emit a normalized, git-compatible patch.
pub fn repair_and_validate(repo_root: &Path, patch: &str) -> ValidationReport {
    let mut out = String::new();
    let mut issues = vec![];
    let parsed = parse(patch);
    if parsed.is_empty() {
        issues.push("no file sections (---/+++) found".into());
    }
    for f in &parsed {
        let is_new = f.old_path == "/dev/null";
        let is_delete = f.new_path == "/dev/null";
        let path = if is_new { &f.new_path } else { &f.old_path };
        let original = if is_new { Some(String::new()) } else { super::git_reader::read_text(&repo_root.join(path)) };
        let Some(original) = original else {
            issues.push(format!("{path}: file not found or unreadable"));
            continue;
        };
        if is_new && repo_root.join(path).exists() {
            issues.push(format!("{path}: marked as new but already exists"));
        }
        let file_lines: Vec<&str> = original.lines().collect();
        let mut anchored: Vec<(usize, &Hunk)> = vec![];
        for (i, h) in f.hunks.iter().enumerate() {
            let old_block: Vec<&str> = h.lines.iter().filter(|(c, _)| matches!(c, ' ' | '-')).map(|(_, s)| s.as_str()).collect();
            let hint = h.old_start.saturating_sub(1);
            match find_block(&file_lines, &old_block, hint, false).or_else(|| find_block(&file_lines, &old_block, hint, true)) {
                Some(pos) => anchored.push((pos, h)),
                None => issues.push(format!("{path}: hunk #{} context does not match current file", i + 1)),
            }
        }
        anchored.sort_by_key(|(p, _)| *p);
        for w in anchored.windows(2) {
            let old_len = w[0].1.lines.iter().filter(|(c, _)| matches!(c, ' ' | '-')).count();
            if w[0].0 + old_len > w[1].0 {
                issues.push(format!("{path}: overlapping hunks"));
            }
        }
        out.push_str(&format!(
            "diff --git a/{p} b/{q}\n--- {o}\n+++ {n}\n",
            p = path,
            q = if is_delete { path } else { &f.new_path },
            o = if is_new { "/dev/null".to_string() } else { format!("a/{path}") },
            n = if is_delete { "/dev/null".to_string() } else { format!("b/{}", f.new_path) }
        ));
        let mut delta: i64 = 0;
        for (pos, h) in anchored {
            let old_len = h.lines.iter().filter(|(c, _)| matches!(c, ' ' | '-')).count();
            let new_len = h.lines.iter().filter(|(c, _)| matches!(c, ' ' | '+')).count();
            // Use exact on-disk text for context/removed lines (loose matches fix whitespace drift).
            let mut disk_i = pos;
            let body: Vec<String> = h
                .lines
                .iter()
                .map(|(c, s)| match c {
                    ' ' | '-' => {
                        let l = format!("{c}{}", file_lines.get(disk_i).copied().unwrap_or(s));
                        disk_i += 1;
                        l
                    }
                    _ => format!("{c}{s}"),
                })
                .collect();
            let old_start = if old_len == 0 { pos } else { pos + 1 };
            let new_start = match (old_len, new_len) {
                (0, _) => pos as i64 + delta + 1,
                (_, 0) => old_start as i64 + delta - 1,
                _ => old_start as i64 + delta,
            }
            .max(0);
            out.push_str(&format!("@@ -{old_start},{old_len} +{new_start},{new_len} @@\n"));
            for l in body {
                out.push_str(&l);
                out.push('\n');
            }
            delta += new_len as i64 - old_len as i64;
        }
    }
    ValidationReport { valid: issues.is_empty(), normalized_patch: out, issues, files: parsed.iter().map(|f| f.new_path.clone()).collect() }
}

/// Apply a single-file patch in memory (used for side-by-side preview and tests). Never touches disk.
pub fn apply_in_memory(original: &str, f: &FilePatch) -> anyhow::Result<String> {
    let src: Vec<&str> = original.lines().collect();
    let mut out: Vec<String> = vec![];
    let mut cursor = 0usize;
    for h in &f.hunks {
        let has_old = h.lines.iter().any(|(c, _)| matches!(c, ' ' | '-'));
        let start = if has_old { h.old_start.saturating_sub(1) } else { h.old_start };
        anyhow::ensure!(start >= cursor && start <= src.len(), "hunk out of order");
        out.extend(src[cursor..start].iter().map(|s| s.to_string()));
        cursor = start;
        for (c, s) in &h.lines {
            match c {
                ' ' | '-' => {
                    anyhow::ensure!(src.get(cursor) == Some(&s.as_str()), "context mismatch at line {}", cursor + 1);
                    if *c == ' ' {
                        out.push(s.clone());
                    }
                    cursor += 1;
                }
                '+' => out.push(s.clone()),
                _ => {}
            }
        }
    }
    out.extend(src[cursor..].iter().map(|s| s.to_string()));
    Ok(out.join("\n") + if original.ends_with('\n') || original.is_empty() { "\n" } else { "" })
}

pub fn patches_dir() -> PathBuf {
    crate::state::app_data_dir().join("patches")
}

pub fn save(name: &str, patch: &str) -> anyhow::Result<PathBuf> {
    let dir = patches_dir();
    std::fs::create_dir_all(&dir)?;
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    let path = dir.join(format!("{}_{}.patch", safe.chars().take(60).collect::<String>(), crate::db::now_ms()));
    std::fs::write(&path, patch)?;
    Ok(path)
}

/// `git apply --check` is read-only: it validates against the worktree without modifying it.
pub fn git_apply_check(repo: &Path, patch_file: &Path) -> (bool, String) {
    use std::os::windows::process::CommandExt;
    match std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["apply", "--check", "--verbose"])
        .arg(patch_file)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
    {
        Ok(o) => (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))),
        Err(e) => (false, format!("git not available: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repairs_wrong_hunk_header_and_applies() {
        let dir = std::env::temp_dir().join(format!("aegis_patch_{}", crate::db::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let original = "a\nb\nc\nd\ne\nf\n";
        std::fs::write(dir.join("x.txt"), original).unwrap();
        // header claims line 40 and wrong counts; blank-less context
        let llm = "--- a/x.txt\n+++ b/x.txt\n@@ -40,9 +40,9 @@\n c\n-d\n+D\n e\n";
        let r = repair_and_validate(&dir, llm);
        assert!(r.valid, "{:?}", r.issues);
        assert!(r.normalized_patch.contains("@@ -3,3 +3,3 @@"), "{}", r.normalized_patch);
        let fp = &parse(&r.normalized_patch)[0];
        assert_eq!(apply_in_memory(original, fp).unwrap(), "a\nb\nc\nD\ne\nf\n");
        let saved = dir.join("p.patch");
        std::fs::write(&saved, &r.normalized_patch).unwrap();
        // git apply --check works outside a repo too (applies to the cwd tree)
        let (ok, msg) = git_apply_check(&dir, &saved);
        assert!(ok, "{msg}");
        assert_eq!(std::fs::read_to_string(dir.join("x.txt")).unwrap(), original, "repo must stay untouched");
    }

    #[test]
    fn rejects_mismatched_context() {
        let dir = std::env::temp_dir().join(format!("aegis_patch_bad_{}", crate::db::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("x.txt"), "a\nb\n").unwrap();
        let r = repair_and_validate(&dir, "--- a/x.txt\n+++ b/x.txt\n@@ -1,1 +1,1 @@\n-zzz\n+y\n");
        assert!(!r.valid);
    }
}
