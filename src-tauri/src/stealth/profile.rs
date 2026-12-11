//! Per-target typing profile. Assessment editors auto-close brackets and
//! re-indent; rich editors do not; prose fields want neither.
//!
//! Matched on the foreground window's process image name, window class *and
//! title*. The title matters: `GetClassNameW` on the top-level window returns
//! `Chrome_WidgetWin_1` for every browser tab, so a class-only match can never
//! tell Codility from Google Docs.

use super::typer::{EditorKind, Style};

pub struct Profile {
    pub autopair: bool,
    pub autoindent: bool,
    pub review: bool,
    pub caret_to_end: bool,
    pub editor: EditorKind,
    /// `Some` = force composite for this target. `None` = leave the user's
    /// current toggle alone.
    pub composite: Option<bool>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            autopair: false,
            autoindent: false,
            review: true,
            caret_to_end: true,
            editor: EditorKind::Plain,
            composite: None,
        }
    }
}

fn code_profile() -> Profile {
    Profile {
        autopair: true,
        autoindent: true,
        editor: EditorKind::Code,
        ..Default::default()
    }
}

fn rich_profile() -> Profile {
    Profile {
        autopair: false,
        autoindent: false,
        review: false,
        editor: EditorKind::Rich,
        ..Default::default()
    }
}

/// `image` = exe file name, `class` = window class, `title` = window title.
pub fn for_target(image: &str, class: &str, title: &str) -> Profile {
    let image = image.to_ascii_lowercase();
    let class = class.to_ascii_lowercase();
    let title = title.to_ascii_lowercase();

    // Dedicated assessment binaries.
    const CODE_IMAGES: [&str; 5] = ["codility", "hackerrank", "coderpad", "testdome", "codesignal"];
    if CODE_IMAGES.iter().any(|k| image.contains(k)) {
        return code_profile();
    }

    // Site titles. These are what a browser tab actually gives us.
    const CODE_TITLES: [&str; 7] = [
        "codility",
        "hackerrank",
        "coderpad",
        "testdome",
        "codesignal",
        "leetcode",
        "exercism",
    ];
    if CODE_TITLES.iter().any(|k| title.contains(k)) {
        return code_profile();
    }

    // Rich editors: re-render, do not auto-close, and the arrow-key walk is
    // unreliable. Must be checked before the generic browser branch.
    const RICH_TITLES: [&str; 6] = [
        "google docs",
        "docs.google",
        "notion",
        "word online",
        "office.com",
        "sharepoint",
    ];
    if RICH_TITLES.iter().any(|k| title.contains(k)) {
        return rich_profile();
    }

    // Unknown browser tab: assume a plain field. No autopair (the safer
    // failure: a lost closer is easier to spot than a doubled one), caret to
    // end, review walk left on.
    const BROWSER_CLASSES: [&str; 5] = [
        "chrome_widgetwin",
        "mozilla",
        "firefox",
        "applicationframehost",
        "webview",
    ];
    if BROWSER_CLASSES.iter().any(|k| class.contains(k)) {
        return Profile::default();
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
    fn assessment_titles_match_code_profile() {
        for title in [
            "Codility - Lesson 3",
            "HackerRank - Algorithms",
            "CoderPad | Interview",
            "TestDome - SQL",
            "CodeSignal - Arcade",
        ] {
            let p = for_target("chrome.exe", "Chrome_WidgetWin_1", title);
            assert_eq!(p.editor, EditorKind::Code, "{title}");
            assert!(p.autopair && p.autoindent, "{title}");
        }
    }

    #[test]
    fn assessment_images_match_without_a_title() {
        let p = for_target("CoderPad.exe", "Chrome_WidgetWin_1", "");
        assert_eq!(p.editor, EditorKind::Code);
    }

    #[test]
    fn rich_titles_beat_the_browser_default() {
        for title in ["Essay - Google Docs", "Notion - Notes"] {
            let p = for_target("chrome.exe", "Chrome_WidgetWin_1", title);
            assert_eq!(p.editor, EditorKind::Rich, "{title}");
            assert!(!p.review && !p.autopair, "{title}");
        }
    }

    #[test]
    fn unknown_browser_tab_is_plain_without_autopair() {
        let p = for_target("chrome.exe", "Chrome_WidgetWin_1", "Some page");
        assert_eq!(p.editor, EditorKind::Plain);
        assert!(!p.autopair && p.review && p.caret_to_end);
    }

    #[test]
    fn unknown_target_is_plain() {
        let p = for_target("notepad.exe", "Edit", "Untitled - Notepad");
        assert_eq!(p.editor, EditorKind::Plain);
        assert!(p.review && p.caret_to_end && p.composite.is_none());
    }

    #[test]
    fn apply_overrides_editor_behaviour_only() {
        let p = for_target("", "", "Codility");
        let st = apply(&p, Style::default());
        assert_eq!(st.editor, EditorKind::Code);
        assert!(st.autopair && st.autoindent);
        assert_eq!(st.wpm, Style::default().wpm);
    }
}
