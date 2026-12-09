//! Every externally visible name in one place.

use std::sync::OnceLock;

pub struct Identity {
    pub ns: String,
    pub cred_prefix: String,
    pub app_dir: String,
    pub window_title: String,
    pub decoy_titles: Vec<String>,
}

static ID: OnceLock<Identity> = OnceLock::new();

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|s| !s.trim().is_empty())
}

pub fn init(cfg: &crate::config::Config) {
    ID.get_or_init(|| {
        let seed: u64 = cfg.seed.unwrap_or_else(|| {
            use std::time::{SystemTime, UNIX_EPOCH};
            SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0x5EED)
        });
        let ns = env("RH_NS").or_else(|| cfg.ns.clone()).unwrap_or_else(|| format!("rh{:06x}", seed & 0xFF_FFFF));
        Identity {
            ns,
            cred_prefix: env("RH_CRED_PREFIX").or_else(|| cfg.cred_prefix.clone()).unwrap_or_else(|| "RuntimeHost".into()),
            app_dir: env("RH_APP_DIR").or_else(|| cfg.app_dir.clone()).unwrap_or_else(|| "RuntimeHost".into()),
            window_title: env("RH_TITLE").or_else(|| cfg.window_title.clone()).unwrap_or_else(|| "Settings".into()),
            decoy_titles: cfg.decoy_titles.clone().unwrap_or_else(|| {
                ["Settings", "Zoom Meeting", "Untitled - Notepad", "Sound settings", "Display settings", "Bluetooth & devices"]
                    .iter().map(|s| s.to_string()).collect()
            }),
        }
    });
}

fn id() -> &'static Identity {
    ID.get_or_init(|| Identity {
        ns: "rh".into(),
        cred_prefix: "RuntimeHost".into(),
        app_dir: "RuntimeHost".into(),
        window_title: "Settings".into(),
        decoy_titles: vec!["Settings".into()],
    })
}

pub fn object(kind: &str) -> String {
    format!("Local\\{}.{}.v2", id().ns, kind)
}

pub fn claim_mutex(pid: u32) -> String {
    format!("Local\\{}.claim.{}", id().ns, pid)
}

pub fn cred_target(provider: &str) -> String {
    format!("{}:{}", id().cred_prefix, provider)
}

pub fn app_dir_name() -> &'static str {
    &id().app_dir
}

pub fn next_title() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let d = id();
    if d.decoy_titles.is_empty() {
        return d.window_title.clone();
    }
    let n = SystemTime::now().duration_since(UNIX_EPOCH).map(|x| x.subsec_nanos() as usize).unwrap_or(0);
    d.decoy_titles[n % d.decoy_titles.len()].clone()
}

pub fn static_title() -> String {
    id().window_title.clone()
}
