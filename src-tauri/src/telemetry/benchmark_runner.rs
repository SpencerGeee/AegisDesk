//! Reproducible evaluation harness (PRD §7.2): RAG Recall@5 / MRR / NDCG@5 across retrieval modes,
//! WER, and deterministic WAV replay through VAD + STT (feature `bench-harness`).
use crate::db::hybrid_rag::{search, SearchHit, SearchMode};
use crate::stt::{vad::Vad, AudioFrame, Resampler, FRAME};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoldQuery {
    pub query: String,
    /// A hit is relevant when its `file_path` or `symbol_name` contains any of these.
    pub relevant: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModeScore {
    pub mode: String,
    pub recall_at_5: f64,
    pub mrr: f64,
    pub ndcg_at_5: f64,
    pub mean_search_ms: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RagEvalReport {
    pub queries: usize,
    pub scores: Vec<ModeScore>,
}

fn relevant(hit: &SearchHit, gold: &[String]) -> Option<usize> {
    let hay = format!("{} {}", hit.file_path.replace('\\', "/"), hit.symbol_name.clone().unwrap_or_default()).to_lowercase();
    gold.iter().position(|g| hay.contains(&g.to_lowercase()))
}

/// Score ranked hits against gold targets: (recall@5, reciprocal rank, nDCG@5).
pub fn score(hits: &[SearchHit], gold: &[String]) -> (f64, f64, f64) {
    let mut found = std::collections::HashSet::new();
    let mut rr = 0.0;
    let mut dcg = 0.0;
    for (i, h) in hits.iter().enumerate() {
        if let Some(g) = relevant(h, gold) {
            if rr == 0.0 {
                rr = 1.0 / (i + 1) as f64;
            }
            if i < 5 && found.insert(g) {
                dcg += 1.0 / ((i + 2) as f64).log2();
            }
        }
    }
    let ideal: f64 = (0..gold.len().min(5)).map(|i| 1.0 / ((i + 2) as f64).log2()).sum();
    let recall = found.len() as f64 / gold.len().max(1) as f64;
    (recall, rr, if ideal > 0.0 { dcg / ideal } else { 0.0 })
}

/// Blocking: embeds each query then runs all three modes.
pub fn eval_rag(c: &rusqlite::Connection, embedder: &crate::workspace::embedder::Embedder, project_id: &str, gold: &[GoldQuery]) -> anyhow::Result<RagEvalReport> {
    let embs = embedder.embed(&gold.iter().map(|g| g.query.clone()).collect::<Vec<_>>()).ok();
    let mut scores = vec![];
    for mode in [SearchMode::Hybrid, SearchMode::Bm25, SearchMode::Vector] {
        let (mut r5, mut mrr, mut ndcg, mut ms) = (0.0, 0.0, 0.0, 0.0);
        for (i, g) in gold.iter().enumerate() {
            let emb = embs.as_ref().and_then(|e| e.get(i)).map(|v| v.as_slice());
            if mode == SearchMode::Vector && emb.is_none() {
                continue;
            }
            let t = std::time::Instant::now();
            let hits = search(c, project_id, &g.query, emb, mode, 10)?;
            ms += t.elapsed().as_secs_f64() * 1000.0;
            let (a, b, d) = score(&hits, &g.relevant);
            r5 += a;
            mrr += b;
            ndcg += d;
        }
        let n = gold.len().max(1) as f64;
        scores.push(ModeScore {
            mode: format!("{mode:?}").to_lowercase(),
            recall_at_5: r5 / n,
            mrr: mrr / n,
            ndcg_at_5: ndcg / n,
            mean_search_ms: ms / n,
        });
    }
    Ok(RagEvalReport { queries: gold.len(), scores })
}

fn norm_words(s: &str) -> Vec<String> {
    s.split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

/// Word Error Rate = (S + D + I) / N via word-level Levenshtein.
pub fn wer(reference: &str, hypothesis: &str) -> f64 {
    let (r, h) = (norm_words(reference), norm_words(hypothesis));
    if r.is_empty() {
        return if h.is_empty() { 0.0 } else { 1.0 };
    }
    let mut prev: Vec<usize> = (0..=h.len()).collect();
    for i in 1..=r.len() {
        let mut cur = vec![i; h.len() + 1];
        for j in 1..=h.len() {
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(r[i - 1] != h[j - 1]));
        }
        prev = cur;
    }
    prev[h.len()] as f64 / r.len() as f64
}

/// Load any PCM WAV, downmix and resample to 16 kHz mono, and split into VAD-labelled 512-sample frames.
pub fn wav_to_frames(path: &std::path::Path, vad: &mut Vad) -> anyhow::Result<Vec<AudioFrame>> {
    let mut r = hound::WavReader::open(path)?;
    let spec = r.spec();
    let ch = spec.channels.max(1) as usize;
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = (1i64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|s| s.map(|v| v as f32 / scale)).collect::<Result<_, _>>()?
        }
    };
    let mut rs = Resampler::new(spec.sample_rate, 16_000);
    let mut pcm = vec![];
    for f in samples.chunks(ch) {
        rs.push(f.iter().sum::<f32>() / ch as f32, &mut pcm);
    }
    Ok(pcm
        .chunks(FRAME)
        .filter(|c| c.len() == FRAME)
        .map(|c| AudioFrame { pcm: c.to_vec(), speech: vad.is_speech(c) })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wer_basic() {
        assert_eq!(wer("the cat sat", "the cat sat"), 0.0);
        assert!((wer("use WASAPI loopback capture", "use wasapi loop back capture") - 0.5).abs() < 1e-9);
    }

    #[test]
    fn ranking_metrics() {
        let hit = |p: &str| SearchHit {
            rowid: 0,
            chunk_uid: String::new(),
            source_type: "code".into(),
            file_path: p.into(),
            symbol_name: None,
            start_line: 1,
            end_line: 1,
            content: String::new(),
            score: 0.0,
            project_id: String::new(),
            project_name: String::new(),
        };
        let (r, rr, n) = score(&[hit("x.rs"), hit("src/db/hybrid_rag.rs")], &["hybrid_rag".into()]);
        assert_eq!(r, 1.0);
        assert_eq!(rr, 0.5);
        assert!(n > 0.6 && n < 0.64);
    }

    /// Deterministic replay: `AEGIS_BENCH_WAV=fixture.wav AEGIS_BENCH_REF="reference text" GROQ_API_KEY=… \
    /// cargo test --release --features bench-harness replay_wer -- --nocapture`
    #[cfg(feature = "bench-harness")]
    #[tokio::test]
    async fn replay_wer() {
        use crate::stt::{groq::GroqWhisper, SpeakerChannel, SttEngine, UtteranceEngine};
        let (Ok(wav), Ok(reference), Ok(key)) = (std::env::var("AEGIS_BENCH_WAV"), std::env::var("AEGIS_BENCH_REF"), std::env::var("GROQ_API_KEY")) else {
            eprintln!("skipping: set AEGIS_BENCH_WAV, AEGIS_BENCH_REF, GROQ_API_KEY");
            return;
        };
        let models = crate::state::app_data_dir().join("models");
        let mut vad = Vad::load(&models);
        let frames = wav_to_frames(std::path::Path::new(&wav), &mut vad).unwrap();
        let speech = frames.iter().filter(|f| f.speech).count();
        let (ftx, mut frx) = tokio::sync::mpsc::channel(frames.len() + 16);
        for f in frames.iter().cloned() {
            ftx.send(f).await.unwrap();
        }
        for _ in 0..16 {
            ftx.send(AudioFrame { pcm: vec![0; FRAME], speech: false }).await.unwrap();
        }
        drop(ftx);
        let (otx, mut orx) = tokio::sync::mpsc::channel(64);
        let engine = UtteranceEngine(GroqWhisper::new(zeroize::Zeroizing::new(key)));
        let t = std::time::Instant::now();
        engine.run(SpeakerChannel::Interviewer, &mut frx, &otx).await.unwrap();
        drop(otx);
        let mut hyp = String::new();
        while let Some(d) = orx.recv().await {
            hyp.push_str(&d.text);
            hyp.push(' ');
        }
        let w = wer(&reference, &hyp);
        println!("vad={} frames={} speech_frames={speech} stt_total_ms={:.0} WER={:.3}\nhyp: {hyp}", vad.kind(), frames.len(), t.elapsed().as_secs_f64() * 1000.0, w);
    }
}
