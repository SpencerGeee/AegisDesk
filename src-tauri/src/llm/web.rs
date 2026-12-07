//! Live web search + scraping for questions the indexed repo can't answer.
//! Gemini (Google Search grounding) and Anthropic (server web_search tool) search natively and only when the model
//! decides it needs to, so there is zero added latency otherwise. Other providers get results injected before the call.
//! Backends in order: Firecrawl (search + page scraping), Tavily, keyless DuckDuckGo HTML. URLs pasted into a question
//! are scraped (Firecrawl, else a plain fetch). "Deep" queries scrape full result pages and are injected for every
//! provider. Always time-boxed so a slow search degrades to "no web context" instead of stalling the answer.
use super::{AuthCredential, AuthCredentialProvider};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WebSource {
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone)]
pub struct WebResult {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

/// What to look up on the web for one completion.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WebQuery {
    pub query: String,
    /// Full-page scrape of top results (slower, thorough). Off on the live path.
    #[serde(default)]
    pub deep: bool,
    /// URLs pasted into the question; always scraped.
    #[serde(default)]
    pub urls: Vec<String>,
}

impl WebQuery {
    pub fn from_question(question: &str, deep: bool) -> Self {
        let urls = question
            .split_whitespace()
            .filter(|w| w.starts_with("http://") || w.starts_with("https://"))
            .map(|w| w.trim_end_matches(['.', ',', ')', ']', '>', '"', '\'']).to_string())
            .take(3)
            .collect();
        Self { query: query_from(question), deep, urls }
    }
}

const FAST_BUDGET: Duration = Duration::from_millis(3000);
const DEEP_BUDGET: Duration = Duration::from_secs(25);
const FIRECRAWL: &str = "https://api.firecrawl.dev/v2";

/// Shared client: keeps TLS connections to the search backends warm between questions.
fn client() -> &'static reqwest::Client {
    static C: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36")
            .connect_timeout(Duration::from_secs(3))
            .pool_idle_timeout(Duration::from_secs(90))
            .build()
            .unwrap_or_default()
    })
}

/// Turn a transcript-ish question into a search query: drop speaker tags, keep the tail (the actual question).
pub fn query_from(question: &str) -> String {
    let cleaned: String = question
        .lines()
        .map(|l| l.split_once("] ").map(|(_, t)| t).unwrap_or(l).trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let chars: Vec<char> = cleaned.chars().collect();
    chars[chars.len().saturating_sub(300)..].iter().collect()
}

async fn key(auth: &dyn AuthCredentialProvider, id: &str) -> Option<String> {
    match auth.resolve(id).await {
        Ok(AuthCredential::ApiKey { secret }) if !secret.is_empty() => Some(secret),
        _ => None,
    }
}

/// True when a backend that returns page content (Firecrawl / Tavily) is configured.
pub async fn has_premium(auth: &dyn AuthCredentialProvider) -> bool {
    key(auth, "firecrawl").await.is_some() || key(auth, "tavily").await.is_some()
}

/// Scrape pasted URLs and search, concurrently, within the time budget. Failures yield fewer results, never an error.
pub async fn gather(auth: &dyn AuthCredentialProvider, q: &WebQuery, limit: usize) -> Vec<WebResult> {
    let budget = if q.deep { DEEP_BUDGET } else { FAST_BUDGET };
    let fc = key(auth, "firecrawl").await;
    let pages = futures::future::join_all(q.urls.iter().map(|u| scrape(fc.as_deref(), u)));
    let found = search(auth, fc.as_deref(), &q.query, limit, q.deep);
    let (pages, found) = tokio::time::timeout(budget, async { tokio::join!(pages, found) }).await.unwrap_or_default();
    let mut out: Vec<WebResult> = pages.into_iter().flatten().collect();
    for r in found {
        if !out.iter().any(|o| o.url == r.url) {
            out.push(r);
        }
    }
    out
}

async fn search(auth: &dyn AuthCredentialProvider, firecrawl_key: Option<&str>, query: &str, limit: usize, deep: bool) -> Vec<WebResult> {
    if query.trim().is_empty() {
        return vec![];
    }
    if let Some(k) = firecrawl_key {
        if let Ok(r) = firecrawl_search(k, query, limit, deep).await {
            if !r.is_empty() {
                return r;
            }
        }
    }
    if let Some(k) = key(auth, "tavily").await {
        if let Ok(r) = tavily(&k, query, limit, deep).await {
            if !r.is_empty() {
                return r;
            }
        }
    }
    duckduckgo(query, limit).await.unwrap_or_default()
}

/// Firecrawl /search; deep mode also scrapes each hit to main-content markdown in the same call.
async fn firecrawl_search(key: &str, query: &str, limit: usize, deep: bool) -> anyhow::Result<Vec<WebResult>> {
    let mut body = serde_json::json!({"query": query, "limit": limit});
    if deep {
        body["scrapeOptions"] = serde_json::json!({"formats": ["markdown"], "onlyMainContent": true});
    }
    let v: serde_json::Value = client()
        .post(format!("{FIRECRAWL}/search"))
        .bearer_auth(key)
        .timeout(if deep { Duration::from_secs(22) } else { Duration::from_millis(2200) })
        .json(&body)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(firecrawl_hits(&v))
}

/// v2 returns `data.web[]`; v1 returned `data[]`. Accept both.
fn firecrawl_hits(v: &serde_json::Value) -> Vec<WebResult> {
    let items = v["data"]["web"].as_array().or_else(|| v["data"].as_array()).cloned().unwrap_or_default();
    items
        .iter()
        .filter_map(|r| {
            let url = r["url"].as_str()?.to_string();
            let page = r["markdown"].as_str().filter(|m| !m.trim().is_empty()).map(|m| clip(m, 4000));
            Some(WebResult {
                title: r["title"].as_str().or_else(|| r["metadata"]["title"].as_str()).unwrap_or(&url).to_string(),
                snippet: page.unwrap_or_else(|| r["description"].as_str().unwrap_or_default().to_string()),
                url,
            })
        })
        .collect()
}

/// One page as clean text: Firecrawl markdown when keyed, else a plain fetch with tags stripped.
async fn scrape(firecrawl_key: Option<&str>, url: &str) -> Option<WebResult> {
    if let Some(k) = firecrawl_key {
        let res = client()
            .post(format!("{FIRECRAWL}/scrape"))
            .bearer_auth(k)
            .timeout(Duration::from_secs(20))
            .json(&serde_json::json!({"url": url, "formats": ["markdown"], "onlyMainContent": true}))
            .send()
            .await;
        if let Ok(r) = res {
            if let Ok(v) = r.json::<serde_json::Value>().await {
                if let Some(md) = v["data"]["markdown"].as_str().filter(|m| !m.trim().is_empty()) {
                    let title = v["data"]["metadata"]["title"].as_str().unwrap_or(url).to_string();
                    return Some(WebResult { title, url: url.into(), snippet: clip(md, 8000) });
                }
            }
        }
    }
    let html = client().get(url).timeout(Duration::from_secs(8)).send().await.ok()?.error_for_status().ok()?.text().await.ok()?;
    let title = html
        .split_once("<title")
        .and_then(|(_, t)| t.split_once('>'))
        .map(|(_, t)| text_until(t, "</title>"))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| url.into());
    Some(WebResult { title, url: url.into(), snippet: clip(&html_to_text(&html), 8000) })
}

async fn tavily(key: &str, query: &str, limit: usize, deep: bool) -> anyhow::Result<Vec<WebResult>> {
    let v: serde_json::Value = client()
        .post("https://api.tavily.com/search")
        .bearer_auth(key)
        .timeout(if deep { Duration::from_secs(15) } else { Duration::from_millis(2500) })
        .json(&serde_json::json!({"api_key": key, "query": query, "max_results": limit, "search_depth": if deep { "advanced" } else { "basic" }}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(v["results"]
        .as_array()
        .map(|rs| {
            rs.iter()
                .map(|r| WebResult {
                    title: r["title"].as_str().unwrap_or_default().into(),
                    url: r["url"].as_str().unwrap_or_default().into(),
                    snippet: clip(r["content"].as_str().unwrap_or_default(), if deep { 3000 } else { 600 }),
                })
                .collect()
        })
        .unwrap_or_default())
}

async fn duckduckgo(query: &str, limit: usize) -> anyhow::Result<Vec<WebResult>> {
    let html = client().get("https://html.duckduckgo.com/html/").query(&[("q", query)]).timeout(FAST_BUDGET).send().await?.error_for_status()?.text().await?;
    Ok(parse_ddg(&html, limit))
}

/// ponytail: string scan of DDG's stable `result__a` / `result__snippet` markup; swap for an HTML parser if it drifts.
fn parse_ddg(html: &str, limit: usize) -> Vec<WebResult> {
    let mut out = vec![];
    for block in html.split("class=\"result__a\"").skip(1) {
        let Some(href) = attr(block, "href=\"") else { continue };
        let url = resolve_ddg(&href);
        if url.is_empty() || url.contains("duckduckgo.com/y.js") {
            continue; // ads
        }
        let title = text_until(block.split_once('>').map(|x| x.1).unwrap_or(""), "</a>");
        let snippet = block
            .split_once("class=\"result__snippet\"")
            .and_then(|(_, s)| s.split_once('>'))
            .map(|(_, s)| text_until(s, "</a>"))
            .unwrap_or_default();
        out.push(WebResult { title, url, snippet });
        if out.len() >= limit {
            break;
        }
    }
    out
}

fn attr(s: &str, key: &str) -> Option<String> {
    let rest = &s[s.find(key)? + key.len()..];
    Some(rest[..rest.find('"')?].to_string())
}

fn resolve_ddg(href: &str) -> String {
    let href = decode_entities(href);
    let abs = if href.starts_with("//") { format!("https:{href}") } else { href };
    match reqwest::Url::parse(&abs) {
        Ok(u) if u.path() == "/l/" => u.query_pairs().find(|(k, _)| k == "uddg").map(|(_, v)| v.into_owned()).unwrap_or_default(),
        Ok(u) => u.to_string(),
        Err(_) => String::new(),
    }
}

fn clip(s: &str, max: usize) -> String {
    crate::workspace::engine::truncate(s, max).to_string()
}

/// Body text only: drop script/style/noscript/svg blocks, then strip tags.
fn html_to_text(html: &str) -> String {
    let mut s = html.split_once("<body").map(|(_, b)| format!("<body{b}")).unwrap_or_else(|| html.to_string());
    for tag in ["script", "style", "noscript", "svg"] {
        let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
        while let Some(a) = s.find(&open) {
            let end = s[a..].find(&close).map(|b| a + b + close.len()).unwrap_or(s.len());
            s.replace_range(a..end, " ");
        }
    }
    strip_tags(&s)
}

fn text_until(s: &str, end: &str) -> String {
    strip_tags(s.split(end).next().unwrap_or(""))
}

fn strip_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    decode_entities(&out.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn decode_entities(s: &str) -> String {
    s.replace("&amp;", "&").replace("&quot;", "\"").replace("&#x27;", "'").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ")
}

/// Prompt block for injected results (numbered so the model can cite `[n]`).
pub fn format_results(rs: &[WebResult]) -> String {
    let mut s = String::from("\n\n## Live web results (cite as [n] when used)\n");
    for (i, r) in rs.iter().enumerate() {
        s.push_str(&format!("\n### [{}] {} — {}\n{}\n", i + 1, r.title, r.url, r.snippet));
    }
    s
}

pub fn sources(rs: &[WebResult]) -> Vec<WebSource> {
    rs.iter().map(|r| WebSource { title: r.title.clone(), url: r.url.clone() }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ddg_results_and_skips_ads() {
        let html = r#"<a rel="nofollow" class="result__a" href="https://duckduckgo.com/y.js?ad=1">Ad</a>
<div><a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Ftokio.rs%2Fblog&amp;rut=x">Tokio <b>1.43</b> released</a>
<a class="result__snippet" href="x">Tokio is an <b>async</b> runtime &amp; more</a></div>"#;
        let r = parse_ddg(html, 5);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].url, "https://tokio.rs/blog");
        assert_eq!(r[0].title, "Tokio 1.43 released");
        assert_eq!(r[0].snippet, "Tokio is an async runtime & more");
    }

    #[test]
    fn parses_firecrawl_v2_and_v1_shapes() {
        let v2 = serde_json::json!({"data": {"web": [{"url": "https://a.dev", "title": "A", "description": "d", "markdown": "# Full page"}]}});
        let v1 = serde_json::json!({"data": [{"url": "https://b.dev", "title": "B", "description": "short"}]});
        assert_eq!(firecrawl_hits(&v2)[0].snippet, "# Full page");
        assert_eq!(firecrawl_hits(&v1)[0].snippet, "short");
    }

    #[test]
    fn html_to_text_keeps_body_text_only() {
        let t = html_to_text("<html><head><title>x</title></head><body><script>var a=1;</script><h1>Hello</h1><p>world &amp; co</p><style>p{}</style></body></html>");
        assert_eq!(t, "Hello world & co");
    }

    #[test]
    fn extracts_pasted_urls() {
        let w = WebQuery::from_question("summarise https://example.com/post). please", true);
        assert_eq!(w.urls, vec!["https://example.com/post"]);
    }

    #[test]
    fn query_drops_speaker_tags() {
        assert_eq!(query_from("[Interviewer] what's new in React 19?"), "what's new in React 19?");
    }
}
