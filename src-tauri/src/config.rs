//! Runtime configuration from `rh.toml` beside the executable, overridable by env.

use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    #[default]
    Parity,
    Strict,
    Ghost,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub profile: Profile,
    pub seed: Option<u64>,
    pub ns: Option<String>,
    pub cred_prefix: Option<String>,
    pub app_dir: Option<String>,
    pub window_title: Option<String>,
    pub decoy_titles: Option<Vec<String>>,
    pub inject_delay_ms: Option<u64>,
    pub kernel: Option<bool>,
    pub relay: Option<bool>,
    pub hide_process: Option<bool>,
    pub hook_targets: Option<Vec<String>>,
}

pub fn path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("rh.toml")))
        .unwrap_or_else(|| PathBuf::from("rh.toml"))
}

pub fn load() -> Config {
    let mut cfg: Config = std::fs::read_to_string(path())
        .ok()
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_default();
    if let Ok(p) = std::env::var("RH_PROFILE") {
        cfg.profile = match p.to_ascii_lowercase().as_str() {
            "strict" => Profile::Strict,
            "ghost" => Profile::Ghost,
            _ => Profile::Parity,
        };
    }
    cfg
}

pub fn inject_delay_ms(cfg: &Config) -> u64 {
    cfg.inject_delay_ms.unwrap_or(match cfg.profile {
        Profile::Parity => 0,
        Profile::Strict => 8_000,
        Profile::Ghost => 8_000,
    })
}

pub fn composite(cfg: &Config) -> bool {
    cfg.profile != Profile::Ghost
}
