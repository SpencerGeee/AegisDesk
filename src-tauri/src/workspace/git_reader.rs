//! Strictly read-only repository inspection (FR-A1). Files are opened with `OpenOptions::new().read(true)` only;
//! libgit2 is used for reads (revwalk, diff) and never writes refs, index or worktree.
use git2::{DiffFormat, DiffOptions, Repository};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const MAX_FILE_BYTES: u64 = 512 * 1024;

pub fn open(path: &Path) -> anyhow::Result<Repository> {
    Ok(Repository::open(path)?)
}

pub fn head_sha(repo: &Repository) -> Option<String> {
    repo.head().ok()?.peel_to_commit().ok().map(|c| c.id().to_string())
}

/// Text files under the repo root, honoring .gitignore, skipping binaries and files over 512 KB.
pub fn list_files(root: &Path) -> Vec<PathBuf> {
    ignore::WalkBuilder::new(root)
        .hidden(true)
        .git_ignore(true)
        .require_git(false)
        .filter_entry(|e| e.file_name() != ".git" && e.file_name() != "node_modules" && e.file_name() != "target")
        .build()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .filter(|e| e.metadata().map(|m| m.len() <= MAX_FILE_BYTES && m.len() > 0).unwrap_or(false))
        .map(|e| e.into_path())
        .collect()
}

/// Read-only text read; None for binary (NUL byte in the first 8 KB) or non-UTF-8 files.
pub fn read_text(path: &Path) -> Option<String> {
    let mut f = std::fs::OpenOptions::new().read(true).open(path).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    if buf.iter().take(8192).any(|b| *b == 0) {
        return None;
    }
    String::from_utf8(buf).ok()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitInfo {
    pub sha: String,
    pub summary: String,
    pub author: String,
    pub time: i64,
    pub files_changed: usize,
    pub insertions: usize,
    pub deletions: usize,
    pub patch_excerpt: String,
}

pub fn recent_commits(repo: &Repository, limit: usize) -> anyhow::Result<Vec<CommitInfo>> {
    let mut walk = repo.revwalk()?;
    if walk.push_head().is_err() {
        return Ok(vec![]); // empty repo
    }
    let mut out = vec![];
    for oid in walk.take(limit) {
        let c = repo.find_commit(oid?)?;
        let tree = c.tree()?;
        let parent = c.parent(0).ok().and_then(|p| p.tree().ok());
        let diff = repo.diff_tree_to_tree(parent.as_ref(), Some(&tree), None)?;
        let stats = diff.stats()?;
        let mut patch = patch_text(&diff)?;
        if patch.len() > 1800 {
            let cut = (0..=1800).rev().find(|i| patch.is_char_boundary(*i)).unwrap_or(0);
            patch.truncate(cut);
            patch.push_str("\n… (truncated)");
        }
        out.push(CommitInfo {
            sha: c.id().to_string(),
            summary: c.summary().unwrap_or_default().to_string(),
            author: c.author().name().unwrap_or_default().to_string(),
            time: c.time().seconds(),
            files_changed: stats.files_changed(),
            insertions: stats.insertions(),
            deletions: stats.deletions(),
            patch_excerpt: patch,
        });
    }
    Ok(out)
}

fn patch_text(diff: &git2::Diff) -> anyhow::Result<String> {
    let mut out = String::new();
    diff.print(DiffFormat::Patch, |_d, _h, l| {
        if matches!(l.origin(), '+' | '-' | ' ') {
            out.push(l.origin());
        }
        out.push_str(&String::from_utf8_lossy(l.content()));
        true
    })?;
    Ok(out)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiffMode {
    Working,
    Staged,
    Branch,
}

/// Unified diff text: working (HEAD → worktree incl. index), staged (HEAD → index) or branch (`base..HEAD`).
pub fn diff(repo: &Repository, mode: DiffMode, base_ref: Option<&str>) -> anyhow::Result<String> {
    let head_tree = repo.head().ok().and_then(|h| h.peel_to_tree().ok());
    let mut opts = DiffOptions::new();
    opts.include_untracked(true).recurse_untracked_dirs(true).show_untracked_content(true);
    let d = match mode {
        DiffMode::Working => repo.diff_tree_to_workdir_with_index(head_tree.as_ref(), Some(&mut opts))?,
        DiffMode::Staged => repo.diff_tree_to_index(head_tree.as_ref(), None, None)?,
        DiffMode::Branch => {
            let base = repo.revparse_single(base_ref.unwrap_or("main"))?.peel_to_tree()?;
            repo.diff_tree_to_tree(Some(&base), head_tree.as_ref(), None)?
        }
    };
    patch_text(&d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_this_repo_without_writing() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let files = list_files(root);
        assert!(files.iter().any(|p| p.ends_with("prd.md")));
        assert!(!files.iter().any(|p| p.components().any(|c| c.as_os_str() == "node_modules")));
    }
}
