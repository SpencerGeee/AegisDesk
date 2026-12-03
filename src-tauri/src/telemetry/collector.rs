//! Monotonic latency spans and token/cost ledger (PRD §7.1). One `TelemetryEvent` per answer/trigger.
use crate::db::now_ms;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TelemetryEvent {
    pub id: Option<i64>,
    pub session_id: Option<String>,
    pub project_id: Option<String>,
    pub trigger_type: String,
    pub audio_capture_ms: Option<f64>,
    pub vad_ms: Option<f64>,
    pub stt_ms: Option<f64>,
    pub rag_embed_ms: Option<f64>,
    pub rag_search_ms: Option<f64>,
    pub llm_ttft_ms: Option<f64>,
    pub llm_total_ms: Option<f64>,
    pub end_to_end_ttft_ms: Option<f64>,
    pub audio_jitter_ms: Option<f64>,
    pub dropped_frames: i64,
    pub input_tokens: i64,
    pub cached_tokens: i64,
    pub output_tokens: i64,
    pub estimated_cost_usd: f64,
    pub retrieved_chunk_ids: Option<String>,
    pub created_at: i64,
}

pub fn insert(c: &Connection, e: &mut TelemetryEvent) -> anyhow::Result<()> {
    e.created_at = now_ms();
    c.execute(
        "INSERT INTO telemetry_events(session_id,project_id,trigger_type,audio_capture_ms,vad_ms,stt_ms,rag_embed_ms,rag_search_ms,
            llm_ttft_ms,llm_total_ms,end_to_end_ttft_ms,audio_jitter_ms,dropped_frames,input_tokens,cached_tokens,output_tokens,
            estimated_cost_usd,retrieved_chunk_ids,created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
        params![
            e.session_id, e.project_id, e.trigger_type, e.audio_capture_ms, e.vad_ms, e.stt_ms, e.rag_embed_ms, e.rag_search_ms,
            e.llm_ttft_ms, e.llm_total_ms, e.end_to_end_ttft_ms, e.audio_jitter_ms, e.dropped_frames, e.input_tokens,
            e.cached_tokens, e.output_tokens, e.estimated_cost_usd, e.retrieved_chunk_ids, e.created_at
        ],
    )?;
    e.id = Some(c.last_insert_rowid());
    Ok(())
}

const COLS: &str = "id,session_id,project_id,trigger_type,audio_capture_ms,vad_ms,stt_ms,rag_embed_ms,rag_search_ms,llm_ttft_ms,
    llm_total_ms,end_to_end_ttft_ms,audio_jitter_ms,dropped_frames,input_tokens,cached_tokens,output_tokens,estimated_cost_usd,
    retrieved_chunk_ids,created_at";

pub fn list(c: &Connection, session_id: Option<&str>, limit: i64) -> anyhow::Result<Vec<TelemetryEvent>> {
    let mut stmt = c.prepare(&format!(
        "SELECT {COLS} FROM telemetry_events WHERE (?1 IS NULL OR session_id=?1) ORDER BY id DESC LIMIT ?2"
    ))?;
    let rows = stmt.query_map(params![session_id, limit], |r| {
        Ok(TelemetryEvent {
            id: r.get(0)?,
            session_id: r.get(1)?,
            project_id: r.get(2)?,
            trigger_type: r.get(3)?,
            audio_capture_ms: r.get(4)?,
            vad_ms: r.get(5)?,
            stt_ms: r.get(6)?,
            rag_embed_ms: r.get(7)?,
            rag_search_ms: r.get(8)?,
            llm_ttft_ms: r.get(9)?,
            llm_total_ms: r.get(10)?,
            end_to_end_ttft_ms: r.get(11)?,
            audio_jitter_ms: r.get(12)?,
            dropped_frames: r.get(13)?,
            input_tokens: r.get(14)?,
            cached_tokens: r.get(15)?,
            output_tokens: r.get(16)?,
            estimated_cost_usd: r.get(17)?,
            retrieved_chunk_ids: r.get(18)?,
            created_at: r.get(19)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Percentiles {
    pub n: usize,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
}

pub fn percentiles(mut v: Vec<f64>) -> Percentiles {
    v.retain(|x| x.is_finite());
    if v.is_empty() {
        return Percentiles::default();
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let at = |p: f64| v[((p * (v.len() - 1) as f64).round() as usize).min(v.len() - 1)];
    Percentiles { n: v.len(), p50: at(0.5), p95: at(0.95), p99: at(0.99) }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TelemetrySummary {
    pub ttft: Percentiles,
    pub llm_ttft: Percentiles,
    pub total_cost_usd: f64,
    pub input_tokens: i64,
    pub cached_tokens: i64,
    pub cache_savings_pct: f64,
    pub mean_jitter_ms: f64,
    pub dropped_frames: i64,
}

pub fn summarize(events: &[TelemetryEvent]) -> TelemetrySummary {
    let input: i64 = events.iter().map(|e| e.input_tokens).sum();
    let cached: i64 = events.iter().map(|e| e.cached_tokens).sum();
    let jit: Vec<f64> = events.iter().filter_map(|e| e.audio_jitter_ms).collect();
    TelemetrySummary {
        ttft: percentiles(events.iter().filter_map(|e| e.end_to_end_ttft_ms).collect()),
        llm_ttft: percentiles(events.iter().filter_map(|e| e.llm_ttft_ms).collect()),
        total_cost_usd: events.iter().map(|e| e.estimated_cost_usd).sum(),
        input_tokens: input,
        cached_tokens: cached,
        cache_savings_pct: if input > 0 { cached as f64 / input as f64 * 100.0 } else { 0.0 },
        mean_jitter_ms: if jit.is_empty() { 0.0 } else { jit.iter().sum::<f64>() / jit.len() as f64 },
        dropped_frames: events.iter().map(|e| e.dropped_frames).sum(),
    }
}

/// CSV / JSONL export for thesis tables. Returns the written path.
pub fn export(events: &[TelemetryEvent], format: &str) -> anyhow::Result<std::path::PathBuf> {
    let dir = crate::state::app_data_dir().join("exports");
    std::fs::create_dir_all(&dir)?;
    let ts = now_ms();
    let path = dir.join(format!("benchmark_run_{ts}.{}", if format == "jsonl" { "jsonl" } else { "csv" }));
    let mut out = String::new();
    if format == "jsonl" {
        for e in events {
            out.push_str(&serde_json::to_string(e)?);
            out.push('\n');
        }
    } else {
        out.push_str(&COLS.split(',').map(str::trim).collect::<Vec<_>>().join(","));
        out.push('\n');
        for e in events {
            let v = serde_json::to_value(e)?;
            let row: Vec<String> = COLS
                .split(',')
                .map(|k| match &v[k.trim()] {
                    serde_json::Value::Null => String::new(),
                    serde_json::Value::String(s) => format!("\"{}\"", s.replace('"', "\"\"")),
                    other => other.to_string(),
                })
                .collect();
            out.push_str(&row.join(","));
            out.push('\n');
        }
    }
    std::fs::write(&path, out)?;
    std::fs::write(dir.join(format!("benchmark_summary_{ts}.json")), serde_json::to_string_pretty(&summarize(events))?)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_math() {
        let p = percentiles((1..=100).map(f64::from).collect());
        assert_eq!(p.p50, 51.0);
        assert_eq!(p.p95, 95.0);
        assert_eq!(p.n, 100);
    }
}
