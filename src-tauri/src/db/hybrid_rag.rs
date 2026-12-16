use super::embedding_bytes;
use rusqlite::{named_params, Connection};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchHit {
    pub rowid: i64,
    pub chunk_uid: String,
    pub source_type: String,
    pub file_path: String,
    pub symbol_name: Option<String>,
    pub start_line: i64,
    pub end_line: i64,
    pub content: String,
    pub score: f64,
    pub project_id: String,
    pub project_name: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    Hybrid,
    Bm25,
    Vector,
}

/// Turn free text into a safe FTS5 OR-query of quoted terms.
pub fn fts_query(text: &str) -> String {
    const STOP: &[&str] = &[
        "the", "a", "an", "and", "or", "of", "to", "in", "is", "it", "you", "did", "do", "how", "what", "why",
        "for", "on", "with", "this", "that", "me", "your", "we", "be", "are", "was", "can", "would", "about",
    ];
    let mut terms: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| t.len() > 1 && !STOP.contains(&t.to_lowercase().as_str()))
        .map(|t| format!("\"{}\"", t.to_lowercase()))
        .collect();
    terms.dedup();
    terms.truncate(24);
    terms.join(" OR ")
}

const SELECT_HIT: &str = "c.rowid, c.chunk_uid, c.source_type, c.file_path, c.symbol_name, c.start_line, c.end_line, c.content";

fn row_hit(r: &rusqlite::Row) -> rusqlite::Result<SearchHit> {
    Ok(SearchHit {
        rowid: r.get(0)?,
        chunk_uid: r.get(1)?,
        source_type: r.get(2)?,
        file_path: r.get(3)?,
        symbol_name: r.get(4)?,
        start_line: r.get(5)?,
        end_line: r.get(6)?,
        content: r.get(7)?,
        score: r.get(8)?,
        project_id: r.get(9).unwrap_or_default(),
        project_name: r.get(10).unwrap_or_default(),
    })
}

/// PRD §5.3 hybrid BM25 + sqlite-vec Reciprocal Rank Fusion, plus the two single-signal baselines for evaluation.
pub fn search(c: &Connection, project_id: &str, text: &str, embedding: Option<&[f32]>, mode: SearchMode, top_k: usize) -> anyhow::Result<Vec<SearchHit>> {
    search_inner(c, Some(project_id), text, embedding, mode, top_k)
}

/// Cross-project search over every indexed repo (Mode B multi-bound context):
/// the interviewer can ask about any repo without pre-selecting it.
pub fn search_all(c: &Connection, text: &str, embedding: Option<&[f32]>, mode: SearchMode, top_k: usize) -> anyhow::Result<Vec<SearchHit>> {
    search_inner(c, None, text, embedding, mode, top_k)
}

fn search_inner(c: &Connection, project_id: Option<&str>, text: &str, embedding: Option<&[f32]>, mode: SearchMode, top_k: usize) -> anyhow::Result<Vec<SearchHit>> {
    let fts = fts_query(text);
    let emb = embedding.map(embedding_bytes);
    let mode = match (mode, emb.is_some(), fts.is_empty()) {
        (SearchMode::Hybrid | SearchMode::Vector, false, _) => SearchMode::Bm25,
        (SearchMode::Hybrid, true, true) => SearchMode::Vector,
        (m, _, _) => m,
    };
    if mode == SearchMode::Bm25 && fts.is_empty() {
        return Ok(vec![]);
    }
    let vec_filter = if project_id.is_some() { "project_id = :project_id AND" } else { "" };
    let fts_filter = if project_id.is_some() { "c.project_id = :project_id AND" } else { "" };
    let vec_cte = format!("vec_matches AS (
        SELECT chunk_rowid AS rowid, ROW_NUMBER() OVER (ORDER BY distance ASC) AS vec_rank
        FROM chunks_vec WHERE {vec_filter} embedding MATCH :emb AND k = 20)");
    let fts_cte = format!("fts_matches AS (
        SELECT c.rowid, ROW_NUMBER() OVER (ORDER BY chunks_fts.rank) AS fts_rank
        FROM chunks_fts JOIN chunks c ON c.rowid = chunks_fts.rowid
        WHERE {fts_filter} chunks_fts MATCH :fts ORDER BY fts_rank LIMIT 20)");
    const PROJ_COLS: &str = ", c.project_id, COALESCE(p.name, '')";
    const PROJ_JOIN: &str = " JOIN projects p ON p.id = c.project_id";
    let sql = match mode {
        SearchMode::Hybrid => format!(
            "WITH {vec_cte}, {fts_cte}, combined AS (
                SELECT COALESCE(v.rowid, f.rowid) AS rowid,
                    COALESCE(1.0 / (60.0 + v.vec_rank), 0.0) + COALESCE(1.0 / (60.0 + f.fts_rank), 0.0) AS rrf_score
                FROM vec_matches v FULL OUTER JOIN fts_matches f ON v.rowid = f.rowid)
             SELECT {SELECT_HIT}, combined.rrf_score{PROJ_COLS} FROM combined JOIN chunks c ON c.rowid = combined.rowid{PROJ_JOIN}
             ORDER BY combined.rrf_score DESC LIMIT :top_k"
        ),
        SearchMode::Vector => format!(
            "WITH {vec_cte} SELECT {SELECT_HIT}, 1.0 / (60.0 + v.vec_rank){PROJ_COLS} FROM vec_matches v JOIN chunks c ON c.rowid = v.rowid{PROJ_JOIN}
             ORDER BY v.vec_rank LIMIT :top_k"
        ),
        SearchMode::Bm25 => format!(
            "WITH {fts_cte} SELECT {SELECT_HIT}, 1.0 / (60.0 + f.fts_rank){PROJ_COLS} FROM fts_matches f JOIN chunks c ON c.rowid = f.rowid{PROJ_JOIN}
             ORDER BY f.fts_rank LIMIT :top_k"
        ),
    };
    let mut stmt = c.prepare(&sql)?;
    let top_k = top_k as i64;
    let pid = project_id.unwrap_or("");
    let rows = match (mode, project_id.is_some()) {
        (SearchMode::Hybrid, true) => stmt.query_map(named_params! {":project_id": pid, ":emb": emb, ":fts": fts, ":top_k": top_k}, row_hit)?,
        (SearchMode::Hybrid, false) => stmt.query_map(named_params! {":emb": emb, ":fts": fts, ":top_k": top_k}, row_hit)?,
        (SearchMode::Vector, true) => stmt.query_map(named_params! {":project_id": pid, ":emb": emb, ":top_k": top_k}, row_hit)?,
        (SearchMode::Vector, false) => stmt.query_map(named_params! {":emb": emb, ":top_k": top_k}, row_hit)?,
        (SearchMode::Bm25, true) => stmt.query_map(named_params! {":project_id": pid, ":fts": fts, ":top_k": top_k}, row_hit)?,
        (SearchMode::Bm25, false) => stmt.query_map(named_params! {":fts": fts, ":top_k": top_k}, row_hit)?,
    };
    Ok(rows.collect::<Result<_, _>>()?)
}

/// L1 speculative cache: results retrieved from a stable partial transcript, reused when the final utterance overlaps.
#[derive(Default)]
pub struct SpeculativeCache {
    entry: Mutex<Option<(String, Vec<SearchHit>)>>,
}

fn word_set(s: &str) -> std::collections::HashSet<String> {
    s.split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

impl SpeculativeCache {
    pub fn put(&self, query: &str, hits: Vec<SearchHit>) {
        if let Ok(mut e) = self.entry.lock() {
            *e = Some((query.to_string(), hits));
        }
    }

    /// Returns cached hits when the cached partial covers ≥60% of the final's words (Jaccard-like containment).
    pub fn get(&self, final_text: &str) -> Option<Vec<SearchHit>> {
        let e = self.entry.lock().ok()?;
        let (q, hits) = e.as_ref()?;
        let a = word_set(q);
        let b = word_set(final_text);
        if b.is_empty() {
            return None;
        }
        let overlap = a.intersection(&b).count() as f64 / b.len() as f64;
        (overlap >= 0.6).then(|| hits.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{project_repo as repo, Db};

    #[test]
    fn hybrid_finds_lexical_and_vector_hits() {
        let db = Db::memory();
        db.blocking(|c| {
            let pid = repo::create_project(c, "t", None)?;
            let mk = |name: &str, body: &str| repo::NewChunk {
                source_type: "code",
                file_path: format!("src/{name}.rs"),
                language: Some("rust".into()),
                symbol_name: Some(name.into()),
                symbol_kind: Some("function".into()),
                start_line: 1,
                end_line: 3,
                content_hash: "h".into(),
                content: body.into(),
            };
            let chunks = vec![mk("idempotency_key", "fn idempotency_key() { webhook dedupe }"), mk("render", "fn render() { ui paint }")];
            let mut e1 = vec![0f32; 384];
            e1[0] = 1.0;
            let mut e2 = vec![0f32; 384];
            e2[1] = 1.0;
            repo::insert_chunks(c, &pid, &chunks, &[e1.clone(), e2])?;
            let hits = search(c, &pid, "how did you handle webhook idempotency", Some(&e1), SearchMode::Hybrid, 5)?;
            assert_eq!(hits[0].symbol_name.as_deref(), Some("idempotency_key"));
            let bm = search(c, &pid, "paint", None, SearchMode::Hybrid, 5)?;
            assert_eq!(bm[0].symbol_name.as_deref(), Some("render"));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn search_all_finds_other_project() {
        let db = Db::memory();
        db.blocking(|c| {
            let p1 = repo::create_project(c, "alpha", None)?;
            let p2 = repo::create_project(c, "beta", None)?;
            let mk = |name: &str, body: &str| repo::NewChunk {
                source_type: "code",
                file_path: format!("src/{name}.rs"),
                language: Some("rust".into()),
                symbol_name: Some(name.into()),
                symbol_kind: Some("function".into()),
                start_line: 1,
                end_line: 3,
                content_hash: "h".into(),
                content: body.into(),
            };
            repo::insert_chunks(c, &p1, &[mk("alpha_fn", "fn alpha_fn() { alpha topic }")], &[vec![1.0f32; 384]])?;
            let mut e2 = vec![0f32; 384];
            e2[1] = 1.0;
            repo::insert_chunks(c, &p2, &[mk("beta_fn", "fn beta_fn() { beta topic }")], &[e2])?;
            let hits = search_all(c, "beta topic", None, SearchMode::Hybrid, 5)?;
            assert!(!hits.is_empty());
            assert_eq!(hits[0].project_name, "beta");
            assert_eq!(hits[0].project_id, p2);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn speculative_cache_overlap() {
        let c = SpeculativeCache::default();
        c.put("how did you handle idempotency", vec![]);
        assert!(c.get("How did you handle idempotency in the webhook?").is_some());
        assert!(c.get("tell me about the database schema").is_none());
    }
}
