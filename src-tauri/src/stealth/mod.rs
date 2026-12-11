//! Stealth adjuncts from the rhmon/capture-hook redesign: section-map
//! injection helpers (`inject`), human-paced synthetic typing (`typer`), and
//! LLM-output cleanup (`deslop`). The app's primary paths remain
//! `win32::manual_map` / `win32::inject` and the clipboard; these modules are
//! public API for the modes that need them (see docs/STEALTH.md).
pub mod deslop;
pub mod focus;
pub mod inject;
pub mod profile;
pub mod similarity;
pub mod typer;
pub mod typing;
