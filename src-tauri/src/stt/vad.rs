//! Frame-level VAD (Silero v5 via ONNX Runtime, energy fallback when the model is absent) and the
//! sub-5 ms deterministic question detector (FR-B6).
use super::FRAME;
use std::path::Path;

pub enum Vad {
    Silero { session: ort::session::Session, state: Vec<f32>, context: Vec<f32> },
    Energy { floor: f32 },
}

const CONTEXT: usize = 64;

impl Vad {
    /// Loads `silero_vad.onnx` from the models dir; falls back to an adaptive energy gate.
    pub fn load(models_dir: &Path) -> Self {
        let p = models_dir.join("silero_vad.onnx");
        if p.exists() {
            match ort::session::Session::builder().and_then(|b| b.with_intra_threads(1)).and_then(|b| b.commit_from_file(&p)) {
                Ok(session) => return Vad::Silero { session, state: vec![0.0; 2 * 128], context: vec![0.0; CONTEXT] },
                Err(e) => tracing::warn!("silero load failed, using energy VAD: {e}"),
            }
        }
        Vad::Energy { floor: 0.005 }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Vad::Silero { .. } => "silero",
            Vad::Energy { .. } => "energy",
        }
    }

    /// True when the 512-sample frame contains speech.
    pub fn is_speech(&mut self, frame: &[i16]) -> bool {
        let f: Vec<f32> = frame.iter().map(|s| *s as f32 / 32768.0).collect();
        match self {
            Vad::Silero { session, state, context } => match silero_prob(session, state, context, &f) {
                Ok(p) => p > 0.5,
                Err(e) => {
                    tracing::warn!("silero inference failed, switching to energy VAD: {e}");
                    *self = Vad::Energy { floor: 0.005 };
                    false
                }
            },
            Vad::Energy { floor } => energy_gate(floor, &f),
        }
    }
}

fn energy_gate(floor: &mut f32, f: &[f32]) -> bool {
    let rms = (f.iter().map(|x| x * x).sum::<f32>() / f.len().max(1) as f32).sqrt();
    // noise floor: fast attack downward, slow drift upward
    *floor = if rms < *floor { rms.max(0.0005) } else { *floor * 0.999 + rms * 0.001 };
    rms > (*floor * 3.0).max(0.01)
}

fn silero_prob(session: &mut ort::session::Session, state: &mut [f32], context: &mut [f32], f: &[f32]) -> anyhow::Result<f32> {
    use ort::value::Tensor;
    let mut x = Vec::with_capacity(CONTEXT + FRAME);
    x.extend_from_slice(context);
    x.extend_from_slice(f);
    context.copy_from_slice(&f[f.len() - CONTEXT..]);
    let input = Tensor::from_array(([1usize, CONTEXT + FRAME], x.into_boxed_slice()))?;
    let st = Tensor::from_array(([2usize, 1, 128], state.to_vec().into_boxed_slice()))?;
    let sr = Tensor::from_array((Vec::<usize>::new(), vec![16_000i64].into_boxed_slice()))?;
    let outputs = session.run(ort::inputs!["input" => input, "state" => st, "sr" => sr]?)?;
    let (_, prob) = outputs["output"].try_extract_raw_tensor::<f32>()?;
    let (_, new_state) = outputs["stateN"].try_extract_raw_tensor::<f32>()?;
    state.copy_from_slice(new_state);
    Ok(prob.first().copied().unwrap_or(0.0))
}

/// Acknowledgements and small talk never trigger an answer, whatever their punctuation.
pub fn is_small_talk(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    let words = t.split_whitespace().count();
    const SMALL: &[&str] = &["okay", "ok", "great", "cool", "thanks", "thank you", "sounds good", "makes sense", "got it", "nice", "perfect", "alright", "mm", "hmm", "yeah", "right", "can you hear me", "is that okay", "does that make sense", "how are you"];
    let bare = t.trim_matches(|c: char| !c.is_alphanumeric());
    SMALL.iter().any(|s| bare == *s || (words <= 5 && bare.starts_with(s) && !t.ends_with('?')))
}

/// Flux already decided the turn is over, so any substantive interviewer turn ("I'd love to hear about
/// your Kafka setup") deserves an answer — the regex gate is only needed when silence is the sole signal.
pub fn worth_answering(turn: &str) -> bool {
    turn.split_whitespace().count() >= 4 && !is_small_talk(turn)
}

/// Interrogative-intent score in [0,1]. Deterministic heuristic, no LLM call.
pub fn question_score(text: &str) -> f32 {
    let t = text.trim().to_lowercase();
    let words: Vec<&str> = t.split_whitespace().collect();
    if words.len() <= 2 || is_small_talk(&t) {
        return 0.0;
    }
    const WH: &[&str] = &[
        "how", "why", "what", "when", "where", "which", "who", "can", "could", "would", "should", "do", "does", "did", "is",
        "are", "will", "have", "has", "were", "was", "whats", "what's", "how's",
    ];
    const PROMPTS: &[&str] = &[
        "walk me through", "tell me", "explain", "describe", "talk about", "talk me through", "show me", "go over",
        "help me understand", "what if", "how would", "why did you", "how did you", "can you", "could you", "elaborate",
        "what happens", "what are the trade", "how does", "how do you", "give me", "tell us", "compare",
        "difference between", "pros and cons", "your approach", "your experience", "what would you", "how would you",
        "how about", "any thoughts", "thoughts on", "design a", "write a",
    ];
    let mut s = 0.0f32;
    if t.ends_with('?') {
        s += 0.5;
    }
    let first = words[0].trim_matches(|c: char| !c.is_alphanumeric() && c != '\'');
    if WH.contains(&first) || (words.len() > 1 && matches!(first, "so" | "and" | "okay" | "ok" | "now" | "right") && WH.contains(&words[1].trim_matches(|c: char| !c.is_alphanumeric()))) {
        s += 0.55;
    }
    if PROMPTS.iter().any(|p| t.contains(p)) {
        s += 0.75;
    }
    if words.iter().any(|w| matches!(w.trim_matches(|c: char| !c.is_alphanumeric()), "you" | "your" | "you're")) {
        s += 0.2;
    }
    s.min(1.0)
}

pub const QUESTION_THRESHOLD: f32 = 0.72;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_questions() {
        assert!(question_score("How did you handle idempotency in the webhook?") > QUESTION_THRESHOLD);
        assert!(question_score("Walk me through the retry logic here") > QUESTION_THRESHOLD);
        assert!(question_score("so why did you pick sqlite over postgres") > QUESTION_THRESHOLD);
        assert!(question_score("Okay that sounds good to me thanks") < QUESTION_THRESHOLD);
        assert!(question_score("why?") == 0.0);
        assert!(question_score("What's a mutex?") > QUESTION_THRESHOLD);
        assert!(question_score("Compare REST and gRPC for this service") > QUESTION_THRESHOLD);
        assert!(question_score("Tell us about your experience with Kafka") > QUESTION_THRESHOLD);
        assert!(question_score("Okay great, thanks.") < QUESTION_THRESHOLD);
        assert!(question_score("Does that make sense?") < QUESTION_THRESHOLD);
        assert!(question_score("Can you hear me?") < QUESTION_THRESHOLD);
        assert!(worth_answering("I'd love to hear about your Kafka setup"));
        assert!(!worth_answering("Okay great, thanks."));
        assert!(!worth_answering("Does that make sense?"));
    }

    #[test]
    fn energy_vad_separates_silence_and_tone() {
        let mut v = Vad::Energy { floor: 0.005 };
        let silence = vec![0i16; FRAME];
        let tone: Vec<i16> = (0..FRAME).map(|i| ((i as f32 * 0.2).sin() * 8000.0) as i16).collect();
        for _ in 0..20 {
            assert!(!v.is_speech(&silence));
        }
        assert!(v.is_speech(&tone));
    }
}
