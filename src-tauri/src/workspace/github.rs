//! GitHub sign-in (OAuth device flow, pasted token, or `gh auth token` import) and shallow clones of the
//! user's repos into %APPDATA%/AegisDesk/repos for indexing. The token lives only in Credential Manager
//! ("AegisDesk:github") and in memory for a request; it is never written into a clone's .git/config.
use crate::llm::{http_client, AuthCredential, AuthCredentialProvider};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;
use zeroize::Zeroizing;

const API: &str = "https://api.github.com";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub interval: u64,
    pub expires_in: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct GhRepo {
    pub full_name: String,
    pub default_branch: String,
    pub private: bool,
    pub description: Option<String>,
    pub pushed_at: Option<String>,
    /// Forks are excluded from background auto-index (manual picker only).
    pub fork: bool,
    /// True when the authenticated user owns the repo (auto-index scope).
    pub is_owner: bool,
}

pub async fn token(auth: &dyn AuthCredentialProvider) -> anyhow::Result<Zeroizing<String>> {
    match auth.resolve("github").await? {
        AuthCredential::ApiKey { secret } => Ok(Zeroizing::new(secret.to_string())),
        _ => anyhow::bail!("not signed in to GitHub"),
    }
}

fn gh(rb: reqwest::RequestBuilder, tok: &str) -> reqwest::RequestBuilder {
    rb.bearer_auth(tok).header("User-Agent", "AegisDesk").header("Accept", "application/vnd.github+json").timeout(Duration::from_secs(15))
}

pub async fn device_start(client_id: &str) -> anyhow::Result<DeviceCode> {
    if client_id.trim().is_empty() {
        anyhow::bail!("set your GitHub OAuth App Client ID first (Settings → GitHub)");
    }
    let r = http_client()
        .post("https://github.com/login/device/code")
        .header("Accept", "application/json")
        .form(&[("client_id", client_id.trim()), ("scope", "repo read:user")])
        .send()
        .await?;
    let v: serde_json::Value = r.json().await?;
    if let Some(e) = v["error_description"].as_str().or(v["error"].as_str()) {
        anyhow::bail!("GitHub: {e} (is device flow enabled on the OAuth App?)");
    }
    Ok(serde_json::from_value(v)?)
}

/// Poll until the user approves the code in the browser (or it expires). Returns the access token.
pub async fn device_wait(client_id: &str, code: &DeviceCode) -> anyhow::Result<Zeroizing<String>> {
    let mut interval = code.interval.max(5);
    let deadline = std::time::Instant::now() + Duration::from_secs(code.expires_in.min(900));
    while std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_secs(interval)).await;
        let v: serde_json::Value = http_client()
            .post("https://github.com/login/oauth/access_token")
            .header("Accept", "application/json")
            .form(&[("client_id", client_id.trim()), ("device_code", code.device_code.as_str()), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code")])
            .send()
            .await?
            .json()
            .await?;
        if let Some(t) = v["access_token"].as_str() {
            return Ok(Zeroizing::new(t.to_string()));
        }
        match v["error"].as_str() {
            Some("authorization_pending") => {}
            Some("slow_down") => interval += 5,
            Some(e) => anyhow::bail!("GitHub sign-in failed: {}", v["error_description"].as_str().unwrap_or(e)),
            None => anyhow::bail!("GitHub sign-in: unexpected response"),
        }
    }
    anyhow::bail!("GitHub sign-in code expired, start again")
}

/// Token from an existing GitHub CLI login, if `gh` is installed and signed in.
pub fn gh_cli_token() -> anyhow::Result<Zeroizing<String>> {
    let mut cmd = std::process::Command::new("gh");
    cmd.args(["auth", "token"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().map_err(|_| anyhow::anyhow!("GitHub CLI (gh) not found"))?;
    let t = Zeroizing::new(String::from_utf8_lossy(&out.stdout).trim().to_string());
    if !out.status.success() || t.is_empty() {
        anyhow::bail!("gh is not signed in (run `gh auth login`)");
    }
    Ok(t)
}

pub async fn user(tok: &str) -> anyhow::Result<String> {
    let v: serde_json::Value = gh(http_client().get(format!("{API}/user")), tok).send().await?.error_for_status()?.json().await?;
    Ok(v["login"].as_str().unwrap_or_default().to_string())
}

/// Repos the user can read, most recently pushed first (up to 300).
pub async fn repos(tok: &str) -> anyhow::Result<Vec<GhRepo>> {
    let login = user(tok).await.unwrap_or_default();
    let mut out = vec![];
    for page in 1..=3 {
        let url = format!("{API}/user/repos?per_page=100&page={page}&sort=pushed&affiliation=owner,collaborator,organization_member");
        let v: Vec<serde_json::Value> = gh(http_client().get(url), tok).send().await?.error_for_status()?.json().await?;
        let n = v.len();
        out.extend(v.into_iter().map(|r| GhRepo {
            full_name: r["full_name"].as_str().unwrap_or_default().into(),
            default_branch: r["default_branch"].as_str().unwrap_or("main").into(),
            private: r["private"].as_bool().unwrap_or(false),
            description: r["description"].as_str().map(Into::into),
            pushed_at: r["pushed_at"].as_str().map(Into::into),
            fork: r["fork"].as_bool().unwrap_or(false),
            is_owner: !login.is_empty() && r["owner"]["login"].as_str().is_some_and(|o| o.eq_ignore_ascii_case(&login)),
        }));
        if n < 100 {
            break;
        }
    }
    Ok(out)
}

/// Parse a GitHub RFC3339 timestamp ("2026-12-14T22:31:26Z") to unix ms.
/// Returns 0 on anything unparseable (treated as "not newer" by callers only
/// when 0 < updated_at; a never-indexed repo still indexes via chunks==0).
pub fn pushed_ms(s: &str) -> i64 {
    let b = s.as_bytes();
    let num = |a: usize, n: usize| -> Option<i64> { s.get(a..a + n)?.parse().ok() };
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || (b[10] != b'T' && b[10] != b' ') || b[13] != b':' || b[16] != b':' {
        return 0;
    }
    let (Some(y), Some(mo), Some(d), Some(h), Some(mi), Some(se)) = (num(0, 4), num(5, 2), num(8, 2), num(11, 2), num(14, 2), num(17, 2)) else {
        return 0;
    };
    // days_from_civil (Howard Hinnant): days since 1970-01-01.
    let y_adj = if mo <= 2 { y - 1 } else { y };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    (((days * 24 + h) * 60 + mi) * 60 + se) * 1000
}

/// Background auto-index scope: the user's own, non-fork repos only.
/// Collaborator/org/fork repos stay manual-only (picker) so a large account
/// cannot silently queue hundreds of clones on connect.
pub fn auto_index_scope(repos: &[GhRepo]) -> Vec<GhRepo> {
    repos.iter().filter(|r| r.is_owner && !r.fork).cloned().collect()
}

fn valid_name(full: &str) -> bool {
    let mut parts = full.split('/');
    let ok = |s: Option<&str>| s.is_some_and(|s| !s.is_empty() && s != "." && s != ".." && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)));
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

pub fn clone_dir(full_name: &str) -> PathBuf {
    let mut p = crate::state::app_data_dir().join("repos");
    for part in full_name.split('/') {
        p.push(part);
    }
    p
}

/// Shallow clone (depth 1) or, if already cloned, fetch + hard reset to the branch tip. Blocking: call in spawn_blocking.
/// This is AegisDesk's own cache copy, never a user's working repo.
pub fn clone_or_sync(full_name: &str, branch: &str, tok: &str, progress: impl Fn(usize, usize)) -> anyhow::Result<PathBuf> {
    if !valid_name(full_name) || branch.is_empty() || branch.contains("..") {
        anyhow::bail!("invalid repository name or branch");
    }
    let dir = clone_dir(full_name);
    let tok = Zeroizing::new(tok.to_string());
    let mut cb = git2::RemoteCallbacks::new();
    // Auth-retry guard: a token without access to this repo fails every
    // credential attempt; abort fast instead of looping forever.
    let cred_attempts = std::sync::atomic::AtomicU32::new(0);
    cb.credentials(move |_, _, _| {
        if cred_attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 8 {
            return Err(git2::Error::from_str("too many credential attempts (token may lack access to this repository)"));
        }
        git2::Cred::userpass_plaintext("x-access-token", &tok)
    });
    // Stall abort: a transfer that makes no progress for 45s (auth-retry loop,
    // dead connection, throttled pack) aborts instead of wedging the whole
    // auto-index queue forever (observed live: 0-byte pack, queue frozen).
    let last_progress = std::sync::Mutex::new(std::time::Instant::now());
    cb.transfer_progress(move |p| {
        let now = std::time::Instant::now();
        if let Ok(mut l) = last_progress.lock() {
            if now.duration_since(*l) > Duration::from_secs(45) {
                return false; // abort transfer -> clone/sync error -> next repo
            }
            *l = now;
        }
        progress(p.received_objects(), p.total_objects());
        true
    });
    let mut fo = git2::FetchOptions::new();
    fo.remote_callbacks(cb).depth(1);
    let url = format!("https://github.com/{full_name}.git");
    let repo = match git2::Repository::open(&dir) {
        Ok(r) => r,
        Err(_) => {
            if dir.exists() {
                std::fs::remove_dir_all(&dir)?; // half-finished clone from an interrupted run
            }
            std::fs::create_dir_all(&dir)?;
            return git2::build::RepoBuilder::new().branch(branch).fetch_options(fo).clone(&url, &dir).map(|_| dir).map_err(|e| anyhow::anyhow!("clone failed: {}", e.message()));
        }
    };
    let refspec = format!("+refs/heads/{branch}:refs/remotes/origin/{branch}");
    repo.find_remote("origin")?.fetch(&[refspec.as_str()], Some(&mut fo), None).map_err(|e| anyhow::anyhow!("sync failed: {}", e.message()))?;
    let tip = repo.find_reference(&format!("refs/remotes/origin/{branch}"))?.peel_to_commit()?;
    repo.reset(tip.as_object(), git2::ResetType::Hard, None)?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_index_scope_is_own_non_forks_only() {
        let mk = |name: &str, fork: bool, owner: bool| GhRepo {
            full_name: name.into(), default_branch: "main".into(), private: false,
            description: None, pushed_at: None, fork, is_owner: owner,
        };
        let repos = vec![
            mk("me/alpha", false, true),
            mk("me/forked", true, true),
            mk("org/tool", false, false),
            mk("other/lib", false, false),
        ];
        let scoped = auto_index_scope(&repos);
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].full_name, "me/alpha");
    }

    #[test]
    fn pushed_ms_parses_rfc3339() {
        // 2026-12-14T22:31:26Z == 1797287486000 (verified against datetime)
        assert_eq!(pushed_ms("2026-12-14T22:31:26Z"), 1_797_287_486_000);
        assert_eq!(pushed_ms("1970-01-01T00:00:00Z"), 0);
        assert_eq!(pushed_ms("garbage"), 0);
        assert!(pushed_ms("2026-12-15T00:00:00Z") > pushed_ms("2026-12-14T22:31:26Z"));
    }

    #[test]
    fn rejects_path_tricks() {
        assert!(valid_name("octo/hello-world"));
        assert!(valid_name("a.b/c_d"));
        for bad in ["..", "../x", "a/..", "a/b/c", "a", "a/", "/b", "a\\b/c", "a/b c"] {
            assert!(!valid_name(bad), "{bad}");
        }
    }
}
