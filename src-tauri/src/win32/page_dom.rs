//! Browser page context via Chrome DevTools Protocol (`--remote-debugging-port`).
//!
//! When the browser was launched with a debugging port (the proctor harness and
//! any CDP-launched Chrome), the exact page text and the exact editor contents
//! are available locally — no screenshots, no OCR guessing at identifiers.
//! Extraction is channel-ordered by fidelity, verified live on HackerRank:
//! Monaco model value (exact, complete) > Ace > CodeMirror 5 > CodeMirror 6
//! view state > rich-text contenteditable (Docs/Notion/Quill/ProseMirror) >
//! largest textarea. Monaco DOM view-lines and the Monaco textarea are NOT
//! used: both are virtualized/truncated renderings of the file.
//! Same-origin iframes are walked recursively (several coding platforms host
//! the editor in a frame). All channels are best-effort: any failure yields
//! `None` and the caller falls back to OCR/vision silently.
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use std::time::Duration;

use tokio_tungstenite::tungstenite::Message;

pub const CDP_HTTP: &str = "http://127.0.0.1:9222/json/list";

#[derive(Debug, Clone, Default)]
pub struct DomContext {
    pub url: String,
    pub title: String,
    /// Visible page text (statement, examples, test output, furniture).
    pub text: String,
    /// Exact editor/file contents when an editor channel matched.
    pub editor: String,
    /// Which channel produced `editor` ("monaco", "ace", "codemirror6", ...).
    pub editor_kind: String,
    /// Current text selection in the page, if any.
    pub selected: String,
}

#[derive(Debug, Deserialize)]
struct Target {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(rename = "webSocketDebuggerUrl", default)]
    ws_url: String,
}

/// Strip browser chrome suffixes from a Win32 window title so it can be
/// compared with a tab title ("Problem | HackerRank - Google Chrome").
fn title_core(fg_title: &str) -> &str {
    let t = fg_title.trim();
    for suf in [
        " - Google Chrome for Testing",
        " - Google Chrome",
        " - Microsoft\u{200b} Edge",
        " - Microsoft Edge",
        " - Mozilla Firefox",
        " - Brave",
        " \u{2014} Mozilla Firefox",
    ] {
        if let Some(core) = t.strip_suffix(suf) {
            return core.trim();
        }
    }
    t
}

const CODING_HOSTS: &[&str] = &[
    "hackerrank.com",
    "leetcode.com",
    "codility.com",
    "codesignal.com",
    "coderpad.io",
    "hackerearth.com",
    "testdome.com",
    "devskiller.com",
    "karat.com",
    "qualified.io",
    "codepair.io",
    "interviewing.io",
];

/// Score a CDP page target for "this is the page the user is looking at".
/// Foreground-title match dominates; coding-platform URLs break ties.
fn target_score(t: &Target, fg_title: &str) -> i32 {
    if t.kind != "page" || !t.ws_url.starts_with("ws://") {
        return i32::MIN;
    }
    let url = t.url.to_lowercase();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return i32::MIN;
    }
    let mut score = 0;
    let core = title_core(fg_title);
    if !core.is_empty() && !t.title.is_empty() {
        if t.title == core {
            score += 100;
        } else if t.title.contains(core) || core.contains(&t.title) {
            score += 80;
        }
    }
    if CODING_HOSTS.iter().any(|h| url.contains(h)) {
        score += 30;
    }
    if url.contains("/problem") || url.contains("/challenge") || url.contains("/question") || url.contains("/contest") {
        score += 10;
    }
    score
}

/// True when the foreground window title corresponds to this tab — the gate
/// that keeps a background browser tab from hijacking screen context away
/// from whatever app is actually in front (IDE, notes, chat).
pub fn foreground_match(dom_title: &str, fg_title: &str) -> bool {
    let core = title_core(fg_title);
    if core.is_empty() || dom_title.is_empty() {
        return false;
    }
    fg_title.contains(dom_title) || dom_title.contains(core) || dom_title == core
}

fn pick_target<'a>(targets: &'a [Target], fg_title: &str) -> Option<&'a Target> {
    targets.iter().max_by_key(|t| target_score(t, fg_title)).filter(|t| target_score(t, fg_title) > i32::MIN)
}

/// The extraction script. One self-contained expression; every channel is
/// individually guarded so a hostile/broken page cannot make it throw.
const EXTRACT_JS: &str = r#"(() => {
  const cap = (s, n) => { s = String(s || ''); return s.length > n ? s.slice(0, n) : s; };
  const fromDoc = (doc, win) => {
    const out = [];
    const push = (kind, text) => { text = String(text || ''); if (text.trim().length >= 8) out.push({ kind, text: cap(text, 24000) }); };
    try { (win.monaco?.editor?.getModels?.() || []).forEach((m) => { try { push('monaco', m.getValue()); } catch (e) {} }); } catch (e) {}
    try { if (win.ace && win.ace.edit) doc.querySelectorAll('.ace_editor').forEach((el) => { try { push('ace', win.ace.edit(el).getValue()); } catch (e) {} }); } catch (e) {}
    try { doc.querySelectorAll('.CodeMirror').forEach((el) => { try { if (el.CodeMirror) push('codemirror5', el.CodeMirror.getValue()); } catch (e) {} }); } catch (e) {}
    try { doc.querySelectorAll('.cm-editor').forEach((el) => { try { const v = el.cmView?.view || el._cmView?.view; if (v && v.state) push('codemirror6', v.state.doc.toString()); else { const c = el.querySelector('.cm-content'); if (c) push('codemirror6-dom', c.innerText); } } catch (e) {} }); } catch (e) {}
    try { doc.querySelectorAll('.ql-editor').forEach((el) => push('quill', el.innerText)); } catch (e) {}
    if (out.length) return out;
    try { doc.querySelectorAll('[contenteditable="true"], .tiptap, .ProseMirror').forEach((el) => push('contenteditable', el.innerText)); } catch (e) {}
    return out;
  };
  let editors = [];
  try { editors = fromDoc(document, window); } catch (e) {}
  try { document.querySelectorAll('iframe').forEach((f) => { try { const fw = f.contentWindow, fd = f.contentDocument; if (fw && fd && fw.location.href.startsWith(location.origin)) editors = editors.concat(fromDoc(fd, fw)); } catch (e) {} }); } catch (e) {}
  editors.sort((a, b) => b.text.length - a.text.length);
  const ed = editors[0] || { kind: '', text: '' };
  let ta = '';
  try { document.querySelectorAll('textarea').forEach((t) => { if (t.value && t.value.trim().length > ta.length) ta = t.value; }); } catch (e) {}
  let selected = '';
  try { selected = String(window.getSelection()?.toString() || ''); } catch (e) {}
  return {
    url: location.href,
    title: document.title,
    text: cap(document.body ? document.body.innerText : '', 16000),
    editor: cap(ed.text, 24000),
    editorKind: ed.kind || (ed.text ? 'editor' : (String(ta).trim() ? 'textarea' : '')),
    textarea: ed.text ? '' : cap(ta, 12000),
    selected: cap(selected, 2000),
  };
})()"#;

fn parse_value(v: &serde_json::Value) -> Option<DomContext> {
    let get = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let editor = get("editor");
    let textarea = get("textarea");
    let (editor, editor_kind) = if !editor.trim().is_empty() {
        (editor, get("editorKind"))
    } else if !textarea.trim().is_empty() {
        (textarea, "textarea".to_string())
    } else {
        (String::new(), String::new())
    };
    let url = get("url");
    if url.is_empty() {
        return None;
    }
    Some(DomContext {
        url,
        title: get("title"),
        text: get("text"),
        editor,
        editor_kind,
        selected: get("selected"),
    })
}

/// One poll: discover tabs, pick the foreground-matching page, evaluate the
/// extraction script, return its context. `None` on any failure (no CDP
/// browser, no page target, socket errors) — callers treat that as "fall
/// back to OCR", never as an error worth surfacing.
pub async fn poll_once(client: &reqwest::Client, fg_title: &str) -> Option<DomContext> {
    let timeout = Duration::from_secs(4);
    let fut = async {
        let list: Vec<Target> = client.get(CDP_HTTP).send().await.ok()?.error_for_status().ok()?.json().await.ok()?;
        let target = pick_target(&list, fg_title)?;
        let (mut ws, _) = tokio_tungstenite::connect_async(&target.ws_url).await.ok()?;
        let req = serde_json::json!({
            "id": 1,
            "method": "Runtime.evaluate",
            "params": { "expression": EXTRACT_JS, "returnByValue": true, "awaitPromise": false },
        });
        ws.send(Message::Text(req.to_string().into())).await.ok()?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            let msg = tokio::time::timeout_at(deadline, ws.next()).await.ok()?.and_then(|m| m.ok())?;
            let Message::Text(raw) = msg else { continue };
            let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
            if v.get("id").and_then(|i| i.as_u64()) != Some(1) {
                continue;
            }
            let value = v.get("result")?.get("result")?.get("value")?;
            return parse_value(value);
        }
    };
    tokio::time::timeout(timeout, fut).await.ok().flatten()
}

/// Page-text block stored in `ScreenContext.text` for DOM contexts: a header
/// line (title + URL — preset scoring and solve gates read these) followed by
/// the visible page text. The exact editor contents travel separately.
pub fn page_text(dom: &DomContext) -> String {
    format!("[Page] {} | {}\n{}", dom.title, dom.url, dom.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tgt(kind: &str, title: &str, url: &str, ws: &str) -> Target {
        Target { kind: kind.into(), title: title.into(), url: url.into(), ws_url: ws.into() }
    }

    #[test]
    fn title_core_strips_browser_suffixes() {
        assert_eq!(title_core("Count Elements | HackerRank - Google Chrome"), "Count Elements | HackerRank");
        assert_eq!(title_core("Inbox - Google Chrome for Testing"), "Inbox");
        assert_eq!(title_core("Notes"), "Notes");
    }

    #[test]
    fn pick_target_prefers_foreground_then_coding() {
        let ws = "ws://127.0.0.1:9222/devtools/page/1";
        let targets = vec![
            tgt("page", "Dashboard | HackerRank", "https://www.hackerrank.com/dashboard", ws),
            tgt("page", "Count Elements | HackerRank", "https://www.hackerrank.com/contests/x/challenges/y/problem", ws),
            tgt("browser_ui", "Omnibox", "chrome://omnibox-popup", ws),
            tgt("page", "New Tab", "chrome://newtab/", ws),
        ];
        let picked = pick_target(&targets, "Count Elements | HackerRank - Google Chrome").unwrap();
        assert!(picked.url.contains("/problem"));
        // No foreground match: coding host still beats a generic page.
        let picked2 = pick_target(&targets, "Some Other App").unwrap();
        assert!(picked2.url.contains("hackerrank"));
        // Chrome-internal pages are never eligible.
        assert!(pick_target(&[tgt("page", "New Tab", "chrome://newtab/", ws)], "New Tab").is_none());
    }

    #[test]
    fn parse_value_prefers_editor_then_textarea() {
        let v = serde_json::json!({"url":"https://x.test/p","title":"T","text":"body","editor":"code","editorKind":"monaco","textarea":"ta","selected":""});
        let d = parse_value(&v).unwrap();
        assert_eq!(d.editor, "code");
        assert_eq!(d.editor_kind, "monaco");
        let v2 = serde_json::json!({"url":"https://x.test/p","editor":"","textarea":"ta body"});
        let d2 = parse_value(&v2).unwrap();
        assert_eq!(d2.editor, "ta body");
        assert_eq!(d2.editor_kind, "textarea");
        assert!(parse_value(&serde_json::json!({"title":"no url"})).is_none());
    }

    #[test]
    fn foreground_match_gates_background_tabs() {
        assert!(foreground_match("Count Elements | HackerRank", "Count Elements | HackerRank - Google Chrome"));
        assert!(!foreground_match("Count Elements | HackerRank", "main.rs - Visual Studio Code"));
        assert!(!foreground_match("", "Anything - Google Chrome"));
        assert!(!foreground_match("T", ""));
    }

    #[test]
    fn page_text_has_header() {
        let d = DomContext { url: "https://e.test/a".into(), title: "T".into(), text: "hello".into(), ..Default::default() };
        assert_eq!(page_text(&d), "[Page] T | https://e.test/a\nhello");
    }
}
