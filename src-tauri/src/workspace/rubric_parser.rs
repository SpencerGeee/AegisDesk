//! Rubric ingestion (FR-A3): Markdown / text / PDF (pure-Rust lopdf) → text, plus an offline heuristic decomposer
//! used when no LLM is reachable. The LLM structured pass lives in `engine::extract_criteria`.
use serde::{Deserialize, Serialize};
use std::path::Path;

pub fn read_rubric(path: &Path) -> anyhow::Result<String> {
    let is_pdf = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    if is_pdf {
        let doc = lopdf::Document::load(path)?;
        let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
        return Ok(doc.extract_text(&pages)?);
    }
    super::git_reader::read_text(path).ok_or_else(|| anyhow::anyhow!("rubric is not UTF-8 text: {}", path.display()))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DraftCriterion {
    pub category: String,
    pub weight: f64,
    pub requirement_text: String,
    pub acceptance_check: String,
}

/// Bullet / numbered lines become criteria; the nearest preceding heading becomes the category.
pub fn heuristic_criteria(text: &str) -> Vec<DraftCriterion> {
    let mut category = "General".to_string();
    let mut out = vec![];
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(h) = line.strip_prefix('#') {
            category = h.trim_start_matches('#').trim().to_string();
            continue;
        }
        let item = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .or_else(|| line.strip_prefix("• "))
            .or_else(|| {
                let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
                (digits > 0).then(|| &line[digits..]).and_then(|r| r.strip_prefix(". ").or_else(|| r.strip_prefix(") ")))
            });
        if let Some(item) = item.map(|s| s.trim_start_matches("[ ]").trim()) {
            if item.split_whitespace().count() >= 3 {
                out.push(DraftCriterion {
                    category: category.clone(),
                    weight: 1.0,
                    requirement_text: item.to_string(),
                    acceptance_check: format!("Reviewer can verify: {item}"),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bullets_under_headings() {
        let md = "# Security\n- Validate all webhook signatures\n- ok\n## Testing\n1. Unit tests cover retry logic\n";
        let c = heuristic_criteria(md);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].category, "Security");
        assert_eq!(c[1].category, "Testing");
        assert_eq!(c[1].requirement_text, "Unit tests cover retry logic");
    }
}
