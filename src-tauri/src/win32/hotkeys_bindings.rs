//! Data-driven hotkey table (`src-tauri/bindings.toml`, compiled in via
//! `include_str!`): primary + ordered fallbacks per action. Resolution is
//! conflict-probed — a candidate only counts as chosen when the OS accepts
//! the registration — so a collision surfaces at launch, not mid-interview.

use serde::Deserialize;
use std::collections::HashMap;

#[derive(Debug, Clone, Deserialize)]
pub struct BindingDef {
    pub primary: String,
    #[serde(default)]
    pub fallbacks: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Binding {
    pub action: String,
    pub chosen: String,
}

/// The shipped table. A malformed file yields an empty table (callers fall
/// back to their built-in bindings) rather than failing startup.
pub fn builtin_table() -> HashMap<String, BindingDef> {
    toml::from_str(include_str!("../../bindings.toml")).unwrap_or_default()
}

impl BindingDef {
    /// Primary first, then fallbacks, de-duplicated (a table that lists its
    /// own primary as a fallback must not probe it twice).
    pub fn candidates(&self) -> Vec<String> {
        let mut out = vec![self.primary.clone()];
        for f in &self.fallbacks {
            if !out.contains(f) {
                out.push(f.clone());
            }
        }
        out
    }
}

/// Registers each action's first non-conflicting combination.
/// A conflict is a RegisterHotKey failure — never a guess. `try_register`
/// returns Err(message) when the OS refuses the combination. Actions that
/// exhaust every candidate are reported dead as `"<action>:NONE"`.
pub fn resolve<F>(table: HashMap<String, BindingDef>, mut try_register: F) -> (Vec<Binding>, Vec<String>)
where
    F: FnMut(&str, &str) -> Result<(), String>,
{
    let mut ok = Vec::new();
    let mut dead = Vec::new();
    // Deterministic probe order (action name), independent of map iteration.
    let mut actions: Vec<String> = table.keys().cloned().collect();
    actions.sort();
    for action in actions {
        let def = &table[&action];
        let mut registered = false;
        for cand in def.candidates() {
            match try_register(&action, &cand) {
                Ok(()) => {
                    ok.push(Binding { action: action.clone(), chosen: cand });
                    registered = true;
                    break;
                }
                Err(_) => dead.push(format!("{action}:{cand}")),
            }
        }
        if !registered {
            dead.push(format!("{action}:NONE"));
        }
    }
    (ok, dead)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(primary: &str, fallbacks: &[&str]) -> BindingDef {
        BindingDef { primary: primary.into(), fallbacks: fallbacks.iter().map(|s| s.to_string()).collect() }
    }

    #[test]
    fn first_free_candidate_wins() {
        let mut table = HashMap::new();
        table.insert("peek".to_string(), def("Alt+`", &["Ctrl+Alt+`"]));
        let (ok, dead) = resolve(table, |_, cand| {
            if cand == "Alt+`" { Err("taken".into()) } else { Ok(()) }
        });
        assert_eq!(ok, vec![Binding { action: "peek".into(), chosen: "Ctrl+Alt+`".into() }]);
        assert_eq!(dead, vec!["peek:Alt+`".to_string()]);
    }

    #[test]
    fn exhausted_action_is_dead() {
        let mut table = HashMap::new();
        table.insert("hide".to_string(), def("Ctrl+Shift+H", &["Ctrl+Alt+H"]));
        let (ok, dead) = resolve(table, |_, _| Err("taken".into()));
        assert!(ok.is_empty());
        assert!(dead.contains(&"hide:NONE".to_string()));
        assert_eq!(dead.len(), 3);
    }

    #[test]
    fn shipped_table_parses_with_expected_actions() {
        let t = builtin_table();
        for a in ["peek", "copy", "solve", "notices", "hide", "mute", "exit"] {
            assert!(t.contains_key(a), "bindings.toml missing [{a}]");
            assert!(!t[a].candidates().is_empty());
        }
        assert_eq!(t["hide"].primary, "Ctrl+Shift+H");
        assert_eq!(t["peek"].candidates(), vec!["Alt+`".to_string(), "Ctrl+Alt+`".to_string()]);
    }

    #[test]
    fn candidates_dedup_primary() {
        assert_eq!(def("A", &["A", "B"]).candidates(), vec!["A".to_string(), "B".to_string()]);
    }
}
