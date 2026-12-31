//! Whether what has the keyboard takes text, decided from plain facts about it. `platform/*_focus.rs` gathers them and
//! never reads any text: only kinds, class names and states.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Text {
    /// A text box.
    Yes,
    /// Nothing that could take text.
    No,
    Unknown,
    /// A password box.
    Secret,
}

/// The kinds of control that matter here.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    Edit,
    ComboBox,
    Document,
    Pane,
    Window,
    Group,
    Custom,
    Button,
    CheckBox,
    RadioButton,
    Hyperlink,
    MenuItem,
    TabItem,
    Slider,
    List,
    ListItem,
    Tree,
    TreeItem,
    /// Everything else, such as the cells of a spreadsheet.
    #[default]
    Other,
}

/// The control with the keyboard.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Debug, Default)]
pub struct Element {
    pub kind: Kind,
    pub class: String,
    pub focused: bool,
    pub focusable: bool,
    pub password: bool,
    /// None if it holds no value; else whether that is read-only.
    pub read_only: Option<bool>,
    /// It has UI Automation's text pattern. Not asked for in Chromium.
    pub text_pattern: bool,
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// The app in front runs as administrator and VoiceFlow does not, so nothing VoiceFlow types reaches it.
    pub out_of_reach: bool,
    /// The class of the window in front.
    pub window_class: String,
    /// The file name of the app in front, in lower case.
    pub app: String,
    pub browser: bool,
    /// A text cursor is showing.
    pub caret: bool,
    /// None if it couldn't be asked about in time.
    pub element: Option<Element>,
}

/// Web browsers, where a read-only page takes no text. Other apps built on the same engines, such as chat apps, often
/// send what is typed on such a page to their message box.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_browser(app: &str) -> bool {
    const BROWSERS: [&str; 14] = [
        "chrome",
        "msedge",
        "firefox",
        "brave",
        "opera",
        "vivaldi",
        "comet",
        "arc",
        "chromium",
        "librewolf",
        "waterfox",
        "zen",
        "thorium",
        "iexplore",
    ];
    app.strip_suffix(".exe").is_some_and(|name| BROWSERS.contains(&name))
}

/// The first rule that fits wins. A wrong "no" is the worst mistake, so what is not clear is unknown.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn decide(facts: &Facts) -> Text {
    use Kind::*;
    if facts.out_of_reach {
        return Text::No;
    }
    if facts.window_class == "ConsoleWindowClass" || facts.element.as_ref().is_some_and(|e| e.class == "TermControl") {
        return Text::Yes;
    }
    // The desktop and the taskbar.
    if matches!(facts.window_class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
        return Text::No;
    }
    let Some(element) = &facts.element else { return Text::Unknown };
    let writable = element.read_only == Some(false);
    // Chromium first answers with an empty pane, and properly a moment later.
    let container = matches!(element.kind, Pane | Window | Group | Custom);
    if !element.focused || (container && !element.password && !facts.caret && !writable) {
        return Text::Unknown;
    }
    if element.password {
        return Text::Secret;
    }
    if facts.caret || element.kind == Edit || (matches!(element.kind, ComboBox | Document) && writable) {
        return Text::Yes;
    }
    // Such as Word.
    if element.kind == Document && element.text_pattern && element.read_only.is_none() {
        return Text::Yes;
    }
    if element.kind == Document && element.focusable && element.read_only == Some(true) {
        return if facts.browser { Text::No } else { Text::Unknown };
    }
    let item = matches!(element.kind, List | ListItem | Tree | TreeItem) && facts.app == "explorer.exe";
    if item || matches!(element.kind, Button | CheckBox | RadioButton | Hyperlink | MenuItem | TabItem | Slider) {
        return Text::No;
    }
    Text::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(kind: Kind) -> Facts {
        let element = Element { kind, focused: true, focusable: true, ..Default::default() };
        Facts { window_class: "Notepad".into(), app: "app.exe".into(), element: Some(element), ..Default::default() }
    }

    fn with(mut facts: Facts, change: impl FnOnce(&mut Element)) -> Facts {
        change(facts.element.as_mut().unwrap());
        facts
    }

    #[test]
    fn an_administrator_app_is_out_of_reach_whatever_has_the_keyboard() {
        assert_eq!(decide(&Facts { out_of_reach: true, caret: true, ..of(Kind::Edit) }), Text::No);
    }

    #[test]
    fn terminals_take_text() {
        let console = Facts { window_class: "ConsoleWindowClass".into(), element: None, ..Default::default() };
        assert_eq!(decide(&console), Text::Yes);
        let terminal = with(of(Kind::Custom), |e| (e.class, e.focused) = ("TermControl".into(), false));
        assert_eq!(decide(&terminal), Text::Yes);
    }

    #[test]
    fn the_desktop_and_taskbar_take_none() {
        for class in ["Progman", "WorkerW", "Shell_TrayWnd"] {
            assert_eq!(decide(&Facts { window_class: class.into(), ..of(Kind::Edit) }), Text::No, "{class}");
        }
    }

    #[test]
    fn no_answer_or_an_empty_container_is_unknown() {
        assert_eq!(decide(&Facts { element: None, caret: true, ..of(Kind::Edit) }), Text::Unknown);
        assert_eq!(decide(&with(of(Kind::Edit), |e| e.focused = false)), Text::Unknown);
        for kind in [Kind::Pane, Kind::Window, Kind::Group, Kind::Custom] {
            assert_eq!(decide(&of(kind)), Text::Unknown, "{kind:?}");
            // with a text cursor it is one to type in
            assert_eq!(decide(&Facts { caret: true, ..of(kind) }), Text::Yes, "{kind:?}");
        }
    }

    #[test]
    fn a_password_box_is_secret() {
        assert_eq!(decide(&with(of(Kind::Edit), |e| e.password = true)), Text::Secret);
        assert_eq!(decide(&with(of(Kind::Group), |e| e.password = true)), Text::Secret);
    }

    #[test]
    fn a_text_cursor_means_a_text_box() {
        assert_eq!(decide(&Facts { caret: true, ..of(Kind::Other) }), Text::Yes);
        assert_eq!(decide(&Facts { caret: true, ..of(Kind::Button) }), Text::Yes);
    }

    #[test]
    fn edit_boxes_and_writable_values_take_text() {
        assert_eq!(decide(&of(Kind::Edit)), Text::Yes);
        for kind in [Kind::ComboBox, Kind::Document] {
            assert_eq!(decide(&with(of(kind), |e| e.read_only = Some(false))), Text::Yes, "{kind:?}");
        }
        assert_eq!(decide(&of(Kind::ComboBox)), Text::Unknown);
    }

    #[test]
    fn a_document_with_text_and_no_value_takes_text() {
        assert_eq!(decide(&with(of(Kind::Document), |e| e.text_pattern = true)), Text::Yes);
        assert_eq!(decide(&of(Kind::Document)), Text::Unknown);
    }

    #[test]
    fn a_read_only_page_takes_none_in_a_browser_only() {
        let page = with(of(Kind::Document), |e| e.read_only = Some(true));
        assert_eq!(decide(&Facts { browser: true, ..page.clone() }), Text::No);
        assert_eq!(decide(&page), Text::Unknown);
        let unfocusable = with(page, |e| e.focusable = false);
        assert_eq!(decide(&Facts { browser: true, ..unfocusable }), Text::Unknown);
        assert!(is_browser("msedge.exe") && is_browser("comet.exe"));
        assert!(!is_browser("discord.exe") && !is_browser("slack.exe") && !is_browser("msedgewebview2.exe"));
    }

    #[test]
    fn buttons_and_files_take_none() {
        use Kind::*;
        for kind in [Button, CheckBox, RadioButton, Hyperlink, MenuItem, TabItem, Slider] {
            assert_eq!(decide(&of(kind)), Text::No, "{kind:?}");
        }
        for kind in [List, ListItem, Tree, TreeItem] {
            assert_eq!(decide(&of(kind)), Text::Unknown, "{kind:?}");
            assert_eq!(decide(&Facts { app: "explorer.exe".into(), ..of(kind) }), Text::No, "{kind:?}");
        }
    }

    #[test]
    fn everything_else_is_unknown() {
        // such as a cell in Excel
        assert_eq!(decide(&of(Kind::Other)), Text::Unknown);
    }
}
