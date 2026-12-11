//! Per-target typing profile. Assessment editors auto-close brackets and
//! re-indent; rich editors do not; prose fields want neither.
//!
//! Kills the "edit TOML mid-test" problem: the profile is matched on the
//! foreground process image name and window class at type time, so the
//! `[typing]` table only carries cadence/style defaults.

use super::typer::{EditorKind, Style};

pub struct Profile {
    pub autopair: bool,
    pub autoindent: bool,
    pub review: bool,
    pub caret_to_end: bool,
    pub editor: EditorKind,
    /// Composite the HUD into legacy captures for this target.
    pub composite: bool,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            autopair: false,
            autoindent: false,
            review: true,
            caret_to_end: true,
            editor: EditorKind::Plain,
            composite: false,
        }
    }
}

/// Matched on lowercased process image name, then window class.
pub fn for_target(image: &str, class: &str) -> Profile {
    let image = image.to_ascii_lowercase();
    let class = class.to_ascii_lowercase();

    // Assessment sandboxes: CodeMirror/Monaco, always auto-close.
    let code = ["codility", "hackerrank", "coderpad", "testdome", "codesignal"];
    if code.iter().any(|k| image.contains(k)) {
        return Profile {
            autopair: true,
            autoindent: true,
            editor: EditorKind::Code,
            ..Default::default()
        };
    }

    // Rich text: re-renders, does not auto-close.
    if class.contains("chrome_render") || class.contains("mozilla") {
        // Indistinguishable by class alone (a Docs essay looks like a CoderPad
        // pane); the HUD sends an explicit `editor` hint which wins over this.
        return Profile {
            editor: EditorKind::Rich,
            review: false,
            ..Default::default()
        };
    }

    Profile::default()
}

/// Overlay the profile's editor behaviour on a config-derived style. Cadence
/// fields (wpm/jitter/typos/pauses) stay exactly as configured.
pub fn apply(p: &Profile, mut st: Style) -> Style {
    st.autopair = p.autopair;
    st.autoindent = p.autoindent;
    st.review = p.review;
    st.caret_to_end = p.caret_to_end;
    st.editor = p.editor;
    st
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assessment_images_match_code_profile() {
        for image in ["CoderPad.exe", "hackerrank_helper", "C:\\Apps\\TESTDOME.exe"] {
            let p = for_target(image, "Chrome_WidgetWin_1");
            assert_eq!(p.editor, EditorKind::Code, "{image}");
            assert!(p.autopair && p.autoindent, "{image}");
        }
    }

    #[test]
    fn rich_window_class_matches_rich_profile() {
        let p = for_target("chrome.exe", "Chrome_RenderWidgetHostHWND");
        assert_eq!(p.editor, EditorKind::Rich);
        assert!(!p.review && !p.autopair);
    }

    #[test]
    fn unknown_target_is_plain() {
        let p = for_target("notepad.exe", "Edit");
        assert_eq!(p.editor, EditorKind::Plain);
        assert!(p.review && p.caret_to_end && !p.composite);
    }

    #[test]
    fn apply_overrides_editor_behaviour_only() {
        let p = for_target("codility.exe", "");
        let st = apply(&p, Style::default());
        assert_eq!(st.editor, EditorKind::Code);
        assert!(st.autopair && st.autoindent);
        assert_eq!(st.wpm, Style::default().wpm);
    }
}
