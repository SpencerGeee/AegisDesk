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
    #[serde(default)]
    pub typing: TypingConfig,
    #[serde(default)]
    pub composite: CompositeConfig,
}

/// `[typing]` in rh.toml: human-paced synthetic typing (`stealth::typer`).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default)]
pub struct TypingConfig {
    pub wpm: f32,
    pub typo_rate: f32,
    pub pause_punct: bool,
    pub autopair: bool,
    pub autoindent: bool,
    pub review: bool,
    pub spaces_for_tab: u8,
    pub prefer_code: bool,
    pub flatten_markdown: bool,
    pub max_chars: usize,
}

impl Default for TypingConfig {
    fn default() -> Self {
        Self {
            wpm: 62.0,
            typo_rate: 0.022,
            pause_punct: true,
            autopair: false,
            autoindent: false,
            review: true,
            spaces_for_tab: 4,
            prefer_code: true,
            flatten_markdown: true,
            max_chars: 20_000,
        }
    }
}

/// `[composite]` in rh.toml: whether the HUD is composited into captures.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default)]
pub struct CompositeConfig {
    pub enabled: bool,
}

impl Default for CompositeConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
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
    cfg.composite.enabled && cfg.profile != Profile::Ghost
}

/// Fresh read of the `[typing]` table (rh.toml beside the exe).
pub fn typing() -> TypingConfig {
    load().typing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_table_parses_int_wpm_and_fills_defaults() {
        let cfg: Config = toml::from_str("[typing]\nwpm = 62\n").expect("parse");
        assert_eq!(cfg.typing.wpm, 62.0);
        assert_eq!(cfg.typing.spaces_for_tab, 4);
        assert_eq!(cfg.typing.max_chars, 20_000);
        assert!(cfg.composite.enabled);
    }
}
