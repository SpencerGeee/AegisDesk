use super::{embedding_bytes, new_id, now_ms};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSummary {
    pub id: String,
    pub name: String,
    pub repo_path: Option<String>,
    pub git_head_sha: Option<String>,
    pub chunk_count: i64,
    pub criteria_count: i64,
    pub has_brief: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RubricCriterion {
    pub id: String,
    pub project_id: String,
    pub source_filename: String,
    pub category: String,
    pub weight: f64,
    pub requirement_text: String,
    pub acceptance_check: String,
    pub status: String,
    pub evidence_notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artifact {
    pub id: String,
    pub project_id: String,
    pub artifact_type: String,
    pub title: String,
    pub content: String,
    pub metadata_json: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewChunk {
    pub source_type: &'static str,
    pub file_path: String,
    pub language: Option<String>,
    pub symbol_name: Option<String>,
    pub symbol_kind: Option<String>,
    pub start_line: i64,
    pub end_line: i64,
    pub content_hash: String,
    pub content: String,
}

/// Existing project for a repo path (case/slash-insensitive, as Windows paths are).
pub fn find_by_repo(c: &Connection, repo_path: &str) -> anyhow::Result<Option<String>> {
    let norm = |p: &str| p.trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase();
    let want = norm(repo_path);
    let mut st = c.prepare("SELECT id, repo_path FROM projects WHERE repo_path IS NOT NULL ORDER BY created_at")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (id, p) = row?;
        if norm(&p) == want {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

pub fn create_project(c: &Connection, name: &str, repo_path: Option<&str>) -> anyhow::Result<String> {
    let id = new_id();
    let now = now_ms();
    c.execute(
        "INSERT INTO projects(id,name,repo_path,created_at,updated_at) VALUES (?1,?2,?3,?4,?4)",
        params![id, name, repo_path, now],
    )?;
    Ok(id)
}

pub fn summary(c: &Connection, id: &str) -> anyhow::Result<ProjectSummary> {
    Ok(c.query_row(
        "SELECT p.id,p.name,p.repo_path,p.git_head_sha,
            (SELECT COUNT(*) FROM chunks WHERE project_id=p.id),
            (SELECT COUNT(*) FROM rubric_criteria WHERE project_id=p.id),
            p.brief_markdown IS NOT NULL, p.updated_at
         FROM projects p WHERE p.id=?1",
        [id],
        |r| {
            Ok(ProjectSummary {
                id: r.get(0)?,
                name: r.get(1)?,
                repo_path: r.get(2)?,
                git_head_sha: r.get(3)?,
                chunk_count: r.get(4)?,
                criteria_count: r.get(5)?,
                has_brief: r.get(6)?,
                updated_at: r.get(7)?,
            })
        },
    )?)
}

pub fn list(c: &Connection) -> anyhow::Result<Vec<ProjectSummary>> {
    let ids: Vec<String> = c
        .prepare("SELECT id FROM projects ORDER BY updated_at DESC")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    ids.iter().map(|id| summary(c, id)).collect()
}

pub fn delete_project(c: &Connection, id: &str) -> anyhow::Result<()> {
    c.execute("DELETE FROM chunks_vec WHERE project_id=?1", [id])?;
    c.execute("DELETE FROM projects WHERE id=?1", [id])?;
    Ok(())
}

pub fn set_head(c: &Connection, id: &str, sha: Option<&str>) -> anyhow::Result<()> {
    c.execute(
        "UPDATE projects SET git_head_sha=?2, updated_at=?3 WHERE id=?1",
        params![id, sha, now_ms()],
    )?;
    Ok(())
}

pub fn set_brief(c: &Connection, id: &str, brief: &str, hash: &str) -> anyhow::Result<()> {
    c.execute(
        "UPDATE projects SET brief_markdown=?2, brief_hash=?3, updated_at=?4 WHERE id=?1",
        params![id, brief, hash, now_ms()],
    )?;
    Ok(())
}

pub fn get_brief(c: &Connection, id: &str) -> anyhow::Result<Option<(String, String)>> {
    Ok(c
        .query_row(
            "SELECT brief_markdown, brief_hash FROM projects WHERE id=?1 AND brief_markdown IS NOT NULL",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

pub fn file_hash(c: &Connection, project_id: &str, path: &str) -> anyhow::Result<Option<String>> {
    Ok(c
        .query_row(
            "SELECT sha256 FROM indexed_files WHERE project_id=?1 AND file_path=?2",
            params![project_id, path],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn indexed_paths(c: &Connection, project_id: &str) -> anyhow::Result<Vec<String>> {
    Ok(c
        .prepare("SELECT file_path FROM indexed_files WHERE project_id=?1")?
        .query_map([project_id], |r| r.get(0))?
        .collect::<Result<_, _>>()?)
}

/// Remove all chunks (and their vectors) for a file or source type.
pub fn delete_chunks_where(c: &Connection, project_id: &str, file_path: Option<&str>, source_type: Option<&str>) -> anyhow::Result<()> {
    let filter = "project_id=?1 AND (?2 IS NULL OR file_path=?2) AND (?3 IS NULL OR source_type=?3)";
    c.execute(
        &format!("DELETE FROM chunks_vec WHERE chunk_rowid IN (SELECT rowid FROM chunks WHERE {filter})"),
        params![project_id, file_path, source_type],
    )?;
    c.execute(&format!("DELETE FROM chunks WHERE {filter}"), params![project_id, file_path, source_type])?;
    if let (Some(fp), None) = (file_path, source_type) {
        c.execute("DELETE FROM indexed_files WHERE project_id=?1 AND file_path=?2", params![project_id, fp])?;
    }
    Ok(())
}

pub fn record_file(c: &Connection, project_id: &str, path: &str, sha: &str) -> anyhow::Result<()> {
    c.execute(
        "INSERT INTO indexed_files(project_id,file_path,sha256) VALUES (?1,?2,?3)
         ON CONFLICT(project_id,file_path) DO UPDATE SET sha256=excluded.sha256",
        params![project_id, path, sha],
    )?;
    Ok(())
}

/// Insert chunks (+ optional aligned embeddings). No transaction of its own: callers batch many files in one.
pub fn insert_chunks(c: &Connection, project_id: &str, chunks: &[NewChunk], embeddings: &[Vec<f32>]) -> anyhow::Result<()> {
    let now = now_ms();
    let mut ins = c.prepare_cached(
        "INSERT INTO chunks(chunk_uid,project_id,source_type,file_path,language,symbol_name,symbol_kind,
            start_line,end_line,content_hash,content,token_estimate,updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
    )?;
    for (i, ch) in chunks.iter().enumerate() {
        ins.execute(params![
            new_id(), project_id, ch.source_type, ch.file_path, ch.language, ch.symbol_name, ch.symbol_kind,
            ch.start_line, ch.end_line, ch.content_hash, ch.content, (ch.content.len() / 4) as i64, now
        ])?;
        if let Some(e) = embeddings.get(i) {
            c.execute(
                "INSERT INTO chunks_vec(chunk_rowid, project_id, embedding) VALUES (?1,?2,?3)",
                params![c.last_insert_rowid(), project_id, embedding_bytes(e)],
            )?;
        }
    }
    Ok(())
}

/// path -> sha256 for every indexed file of a project (one query instead of one per file).
pub fn file_hashes(c: &Connection, project_id: &str) -> anyhow::Result<std::collections::HashMap<String, String>> {
    Ok(c
        .prepare("SELECT file_path, sha256 FROM indexed_files WHERE project_id=?1")?
        .query_map([project_id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?)
}

/// Chunk rowids that still lack a vector (background backfill queue).
pub fn unembedded_rowids(c: &Connection) -> anyhow::Result<Vec<i64>> {
    Ok(c
        .prepare("SELECT rowid FROM chunks WHERE rowid NOT IN (SELECT chunk_rowid FROM chunks_vec) ORDER BY rowid")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?)
}

/// (rowid, project_id, embedding text) for the given chunks; deleted rowids are simply absent.
pub fn chunk_embed_texts(c: &Connection, rowids: &[i64]) -> anyhow::Result<Vec<(i64, String, String)>> {
    let mut q = c.prepare_cached(
        "SELECT rowid, project_id, file_path || ' ' || coalesce(symbol_name,'') || char(10) || substr(content,1,1200) FROM chunks WHERE rowid=?1",
    )?;
    let mut out = Vec::with_capacity(rowids.len());
    for id in rowids {
        if let Some(row) = q.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()? {
            out.push(row);
        }
    }
    Ok(out)
}

/// Store backfilled vectors, skipping chunks deleted (re-indexed) while the batch was embedding.
pub fn insert_vectors(c: &mut Connection, rows: &[(i64, String, String)], embs: &[Vec<f32>]) -> anyhow::Result<()> {
    let tx = c.transaction()?;
    for ((rowid, pid, _), e) in rows.iter().zip(embs) {
        let alive: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM chunks WHERE rowid=?1)", [rowid], |r| r.get(0))?;
        if alive {
            tx.execute("INSERT INTO chunks_vec(chunk_rowid, project_id, embedding) VALUES (?1,?2,?3)", params![rowid, pid, embedding_bytes(e)])?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn row_criterion(r: &rusqlite::Row) -> rusqlite::Result<RubricCriterion> {
    Ok(RubricCriterion {
        id: r.get(0)?,
        project_id: r.get(1)?,
        source_filename: r.get(2)?,
        category: r.get(3)?,
        weight: r.get(4)?,
        requirement_text: r.get(5)?,
        acceptance_check: r.get(6)?,
        status: r.get(7)?,
        evidence_notes: r.get(8)?,
    })
}

pub fn criteria(c: &Connection, project_id: &str) -> anyhow::Result<Vec<RubricCriterion>> {
    Ok(c
        .prepare(
            "SELECT id,project_id,source_filename,category,weight,requirement_text,acceptance_check,status,evidence_notes
             FROM rubric_criteria WHERE project_id=?1 ORDER BY rowid",
        )?
        .query_map([project_id], row_criterion)?
        .collect::<Result<_, _>>()?)
}

pub fn insert_criterion(c: &Connection, cr: &RubricCriterion) -> anyhow::Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO rubric_criteria(id,project_id,source_filename,category,weight,requirement_text,acceptance_check,status,evidence_notes)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![cr.id, cr.project_id, cr.source_filename, cr.category, cr.weight, cr.requirement_text, cr.acceptance_check, cr.status, cr.evidence_notes],
    )?;
    Ok(())
}

pub fn update_criterion_status(c: &Connection, id: &str, status: &str, notes: Option<&str>) -> anyhow::Result<()> {
    c.execute(
        "UPDATE rubric_criteria SET status=?2, evidence_notes=COALESCE(?3, evidence_notes) WHERE id=?1",
        params![id, status, notes],
    )?;
    Ok(())
}

pub fn insert_artifact(c: &Connection, project_id: &str, kind: &str, title: &str, content: &str, metadata: Option<&serde_json::Value>) -> anyhow::Result<Artifact> {
    let a = Artifact {
        id: new_id(),
        project_id: project_id.into(),
        artifact_type: kind.into(),
        title: title.into(),
        content: content.into(),
        metadata_json: metadata.map(|m| m.to_string()),
        created_at: now_ms(),
    };
    c.execute(
        "INSERT INTO artifacts(id,project_id,artifact_type,title,content,metadata_json,created_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![a.id, a.project_id, a.artifact_type, a.title, a.content, a.metadata_json, a.created_at],
    )?;
    Ok(a)
}

fn row_artifact(r: &rusqlite::Row) -> rusqlite::Result<Artifact> {
    Ok(Artifact {
        id: r.get(0)?,
        project_id: r.get(1)?,
        artifact_type: r.get(2)?,
        title: r.get(3)?,
        content: r.get(4)?,
        metadata_json: r.get(5)?,
        created_at: r.get(6)?,
    })
}

pub fn artifacts(c: &Connection, project_id: &str) -> anyhow::Result<Vec<Artifact>> {
    Ok(c
        .prepare("SELECT id,project_id,artifact_type,title,content,metadata_json,created_at FROM artifacts WHERE project_id=?1 ORDER BY created_at DESC")?
        .query_map([project_id], row_artifact)?
        .collect::<Result<_, _>>()?)
}

pub fn artifact(c: &Connection, id: &str) -> anyhow::Result<Artifact> {
    Ok(c.query_row(
        "SELECT id,project_id,artifact_type,title,content,metadata_json,created_at FROM artifacts WHERE id=?1",
        [id],
        row_artifact,
    )?)
}

pub fn get_setting<T: for<'de> Deserialize<'de>>(c: &Connection, key: &str) -> anyhow::Result<Option<T>> {
    let raw: Option<String> = c
        .query_row("SELECT value_json FROM settings WHERE key=?1", [key], |r| r.get(0))
        .optional()?;
    Ok(match raw {
        Some(s) => Some(serde_json::from_str(&s)?),
        None => None,
    })
}

pub fn set_setting<T: Serialize>(c: &Connection, key: &str, value: &T) -> anyhow::Result<()> {
    c.execute(
        "INSERT INTO settings(key,value_json) VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json",
        params![key, serde_json::to_string(value)?],
    )?;
    Ok(())
}

/// Top symbols for the frozen brief: largest code chunks by symbol.
pub fn top_symbols(c: &Connection, project_id: &str, limit: i64) -> anyhow::Result<Vec<(String, String, i64, i64)>> {
    Ok(c
        .prepare(
            "SELECT file_path, symbol_name, start_line, end_line FROM chunks
             WHERE project_id=?1 AND source_type='code' AND symbol_name IS NOT NULL AND symbol_kind != 'window'
             ORDER BY (end_line-start_line) DESC LIMIT ?2",
        )?
        .query_map(params![project_id, limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?)
}

pub fn commit_chunks(c: &Connection, project_id: &str, limit: i64) -> anyhow::Result<Vec<String>> {
    Ok(c
        .prepare("SELECT content FROM chunks WHERE project_id=?1 AND source_type='commit' ORDER BY rowid LIMIT ?2")?
        .query_map(params![project_id, limit], |r| r.get(0))?
        .collect::<Result<_, _>>()?)
}
