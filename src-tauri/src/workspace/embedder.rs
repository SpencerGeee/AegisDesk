//! Local ONNX embeddings: BAAI/bge-small-en-v1.5 (384-d) via fastembed. Lazily initialised (first use downloads
//! ~130 MB into %APPDATA%\AegisDesk\models). If unavailable (offline first run), callers fall back to BM25-only.
use fastembed::{EmbeddingModel, InitOptions, TextEmbedding};
use std::path::PathBuf;
use std::sync::Mutex;

pub const DIM: usize = 384;
const MAX_CHARS: usize = 2000;

pub struct Embedder {
    cache_dir: PathBuf,
    model: Mutex<Option<TextEmbedding>>,
}

impl Embedder {
    pub fn new(cache_dir: PathBuf) -> Self {
        Self { cache_dir, model: Mutex::new(None) }
    }

    /// Blocking: call from `spawn_blocking`.
    pub fn embed(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        let mut guard = self.model.lock().map_err(|_| anyhow::anyhow!("embedder poisoned"))?;
        if guard.is_none() {
            let opts = InitOptions::new(EmbeddingModel::BGESmallENV15)
                .with_cache_dir(self.cache_dir.clone())
                .with_show_download_progress(false);
            *guard = Some(TextEmbedding::try_new(opts)?);
        }
        let model = guard.as_ref().ok_or_else(|| anyhow::anyhow!("embedder not initialised"))?;
        let clipped: Vec<String> = texts
            .iter()
            .map(|t| t.char_indices().nth(MAX_CHARS).map(|(i, _)| t[..i].to_string()).unwrap_or_else(|| t.clone()))
            .collect();
        let out = model.embed(clipped, Some(64))?;
        anyhow::ensure!(out.iter().all(|v| v.len() == DIM), "unexpected embedding dim");
        Ok(out)
    }

    pub fn embed_one(&self, text: &str) -> anyhow::Result<Vec<f32>> {
        self.embed(&[text.to_string()])?.pop().ok_or_else(|| anyhow::anyhow!("empty embedding"))
    }
}
