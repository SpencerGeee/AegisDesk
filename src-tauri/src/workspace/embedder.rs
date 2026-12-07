//! Local ONNX embeddings: BAAI/bge-small-en-v1.5 (384-d) via fastembed. Lazily initialised (first use downloads
//! ~130 MB into %APPDATA%\AegisDesk\models). If unavailable (offline first run), callers fall back to BM25-only.
//! The model is shared behind an Arc and `embed` takes `&self`, so a query embedding never queues behind the
//! background backfill (ort sessions are safe to run concurrently).
use fastembed::{EmbeddingModel, InitOptions, TextEmbedding};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub const DIM: usize = 384;
/// 256 tokens: ~2.5x cheaper than bge's 512 max on CPU (attention is quadratic). BM25 still sees the full chunk.
const MAX_TOKENS: usize = 256;
const MAX_CHARS: usize = 1000;

pub struct Embedder {
    cache_dir: PathBuf,
    model: Mutex<Option<Arc<TextEmbedding>>>,
}

impl Embedder {
    pub fn new(cache_dir: PathBuf) -> Self {
        Self { cache_dir, model: Mutex::new(None) }
    }

    fn model(&self) -> anyhow::Result<Arc<TextEmbedding>> {
        let mut guard = self.model.lock().map_err(|_| anyhow::anyhow!("embedder poisoned"))?;
        if let Some(m) = guard.as_ref() {
            return Ok(m.clone());
        }
        let opts = InitOptions::new(EmbeddingModel::BGESmallENV15)
            .with_cache_dir(self.cache_dir.clone())
            .with_max_length(MAX_TOKENS)
            .with_show_download_progress(false);
        let m = Arc::new(TextEmbedding::try_new(opts)?);
        *guard = Some(m.clone());
        Ok(m)
    }

    /// Blocking: call from `spawn_blocking`.
    pub fn embed(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        let model = self.model()?;
        let clipped: Vec<&str> = texts.iter().map(|t| crate::workspace::engine::truncate(t, MAX_CHARS)).collect();
        let out = model.embed(clipped, Some(32))?;
        anyhow::ensure!(out.iter().all(|v| v.len() == DIM), "unexpected embedding dim");
        Ok(out)
    }

    pub fn embed_one(&self, text: &str) -> anyhow::Result<Vec<f32>> {
        self.embed(&[text.to_string()])?.pop().ok_or_else(|| anyhow::anyhow!("empty embedding"))
    }
}
