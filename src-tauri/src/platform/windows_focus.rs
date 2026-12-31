//! Gathers the facts `focus.rs` decides on, with UI Automation and the system's text cursor.
//!
//! Privacy: it asks what kind of control has the keyboard, its class name, which patterns it has and whether it is
//! read-only, focused or a password box. It never asks for a name, a value or any text.
//!
//! Runs on a thread of its own, without windows, and gives up on an app that doesn't answer.
use crate::focus::{self, Element, Facts, Kind, Text};
use windows::{
    Win32::{
        Foundation::{CloseHandle, E_ACCESSDENIED, HANDLE, HWND},
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::{
            Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
            Threading::{
                GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
            Variant::{VARIANT, VT_I4},
        },
        UI::{
            Accessibility::*,
            WindowsAndMessaging::{
                GUITHREADINFO, GetClassNameW, GetGUIThreadInfo, GetWindowThreadProcessId, OBJID_CARET,
            },
        },
    },
    core::{Interface, PWSTR},
};

/// How long an app is given to answer, in milliseconds.
const PATIENCE: u32 = 300;
/// MSAA's "not shown" state.
const INVISIBLE: i32 = 0x8000;

pub struct Probe {
    automation: Option<IUIAutomation2>,
    elevated: bool,
}

impl Probe {
    pub fn new() -> Self {
        // SAFETY: COM is initialized on this thread, which keeps it for its life; the calls have no other
        // preconditions.
        let automation = unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            CoCreateInstance::<_, IUIAutomation2>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()
        };
        if let Some(automation) = &automation {
            // SAFETY: the interface is alive.
            unsafe {
                let _ = automation.SetConnectionTimeout(PATIENCE);
                let _ = automation.SetTransactionTimeout(PATIENCE);
            }
        }
        // SAFETY: the pseudo handle of this process needs no closing.
        let elevated = elevated(unsafe { GetCurrentProcess() }).unwrap_or(false);
        Self { automation, elevated }
    }

    /// Whether what has the keyboard in `window` takes text. `own_is_target`: text may go into our own window, which is
    /// so in the scratchpad, or in a test.
    pub fn read(&mut self, window: usize, own_is_target: bool) -> Text {
        #[cfg(debug_assertions)]
        let began = std::time::Instant::now();
        let hwnd = HWND(window as *mut _);
        let mut process = 0;
        // SAFETY: a window that has gone is reported by the call; the pointer is valid for it.
        let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process)) };
        let own = process == std::process::id();
        // Otherwise nothing is typed into our own window.
        if own && !own_is_target {
            return Text::No;
        }
        let (app, out_of_reach) = look_at(process);
        let window_class = class_of(hwnd);
        // Our own page is one in a browser.
        let browser = own || focus::is_browser(&app);
        let chromium = browser || window_class.starts_with("Chrome_WidgetWin");
        let facts = Facts {
            out_of_reach: out_of_reach && !self.elevated,
            element: self.element(chromium),
            caret: caret(hwnd, thread),
            window_class,
            app,
            browser,
        };
        let text = focus::decide(&facts);
        #[cfg(debug_assertions)]
        eprintln!("focus: {text:?} in {:.1} ms: {facts:?}", began.elapsed().as_secs_f64() * 1000.0);
        text
    }

    /// The control with the keyboard. None if that couldn't be found out.
    fn element(&self, chromium: bool) -> Option<Element> {
        let automation = self.automation.as_ref()?;
        // SAFETY: the interfaces are alive for these calls, which report a control that has gone.
        unsafe {
            let element = automation.GetFocusedElement().ok()?;
            let kind = kind(element.CurrentControlType().ok()?);
            let read_only = element
                .GetCurrentPattern(UIA_ValuePatternId)
                .ok()
                .and_then(|p| p.cast::<IUIAutomationValuePattern>().ok())
                .and_then(|value| value.CurrentIsReadOnly().ok())
                .map(|b| b.as_bool());
            let framework = element.CurrentFrameworkId().map(|s| s.to_string()).unwrap_or_default();
            // Asked for only where it decides something: it makes browsers do extra work.
            let text_pattern = kind == Kind::Document
                && read_only.is_none()
                && !chromium
                && framework != "Chrome"
                && element.GetCurrentPattern(UIA_TextPatternId).is_ok();
            Some(Element {
                kind,
                class: element.CurrentClassName().map(|s| s.to_string()).unwrap_or_default(),
                focused: element.CurrentHasKeyboardFocus().ok()?.as_bool(),
                focusable: element.CurrentIsKeyboardFocusable().ok()?.as_bool(),
                password: element.CurrentIsPassword().ok()?.as_bool(),
                read_only,
                text_pattern,
            })
        }
    }
}

fn kind(id: UIA_CONTROLTYPE_ID) -> Kind {
    [
        (UIA_EditControlTypeId, Kind::Edit),
        (UIA_ComboBoxControlTypeId, Kind::ComboBox),
        (UIA_DocumentControlTypeId, Kind::Document),
        (UIA_PaneControlTypeId, Kind::Pane),
        (UIA_WindowControlTypeId, Kind::Window),
        (UIA_GroupControlTypeId, Kind::Group),
        (UIA_CustomControlTypeId, Kind::Custom),
        (UIA_ButtonControlTypeId, Kind::Button),
        (UIA_CheckBoxControlTypeId, Kind::CheckBox),
        (UIA_RadioButtonControlTypeId, Kind::RadioButton),
        (UIA_HyperlinkControlTypeId, Kind::Hyperlink),
        (UIA_MenuItemControlTypeId, Kind::MenuItem),
        (UIA_TabItemControlTypeId, Kind::TabItem),
        (UIA_SliderControlTypeId, Kind::Slider),
        (UIA_ListControlTypeId, Kind::List),
        (UIA_ListItemControlTypeId, Kind::ListItem),
        (UIA_TreeControlTypeId, Kind::Tree),
        (UIA_TreeItemControlTypeId, Kind::TreeItem),
    ]
    .into_iter()
    .find_map(|(known, kind)| (known == id).then_some(kind))
    .unwrap_or_default()
}

fn class_of(window: HWND) -> String {
    let mut class = [0u16; 64];
    // SAFETY: a window that has gone is reported by the call; the buffer is valid for it.
    let length = unsafe { GetClassNameW(window, &mut class) };
    String::from_utf16_lossy(&class[..length.max(0) as usize])
}

/// Whether a text cursor is showing: the system's own, or the one apps that draw theirs tell screen readers about.
fn caret(window: HWND, thread: u32) -> bool {
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY: the structure has its size set and is valid for the call.
    if unsafe { GetGUIThreadInfo(thread, &mut info) }.is_ok() && !info.hwndCaret.is_invalid() {
        return true;
    }
    let focus = if info.hwndFocus.is_invalid() { window } else { info.hwndFocus };
    let mut object = std::ptr::null_mut();
    let mut own = VARIANT::default();
    // SAFETY: the object is asked for by its own interface id and owned from here; CHILDID_SELF is the number 0, which
    // the new variant already holds; every pointer is valid for its call.
    unsafe {
        (*own.Anonymous.Anonymous).vt = VT_I4;
        let asked = AccessibleObjectFromWindow(focus, OBJID_CARET.0 as u32, &IAccessible::IID, &mut object);
        if asked.is_err() || object.is_null() {
            return false;
        }
        let caret = IAccessible::from_raw(object);
        let (mut x, mut y, mut width, mut height) = (0, 0, 0, 0);
        if caret.accLocation(&mut x, &mut y, &mut width, &mut height, &own).is_err() {
            return false;
        }
        let hidden = caret.get_accState(&own).is_ok_and(|s| {
            let s = &s.Anonymous.Anonymous;
            s.vt == VT_I4 && s.Anonymous.lVal & INVISIBLE != 0
        });
        (width > 0 || height > 0) && !hidden
    }
}

/// The file name of a process, in lower case, and whether it runs as administrator.
fn look_at(process: u32) -> (String, bool) {
    // SAFETY: the handle is closed below; the buffer and its length are valid for the call.
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process) else {
            return (String::new(), false);
        };
        let mut path = [0u16; 1024];
        let mut length = path.len() as u32;
        let named = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut length);
        let path = if named.is_ok() { String::from_utf16_lossy(&path[..length as usize]) } else { String::new() };
        let name = path.rsplit('\\').next().unwrap_or_default().to_lowercase();
        // Refused a look at its rights: it has more of them than we do.
        let elevated = elevated(handle).unwrap_or_else(|e| e.code() == E_ACCESSDENIED);
        let _ = CloseHandle(handle);
        (name, elevated)
    }
}

fn elevated(process: HANDLE) -> windows::core::Result<bool> {
    let mut token = HANDLE::default();
    let mut elevation = TOKEN_ELEVATION::default();
    let mut length = 0;
    // SAFETY: the token is closed again; the structure and lengths are valid for the calls.
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
        let asked = GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut length,
        );
        let _ = CloseHandle(token);
        asked?;
    }
    Ok(elevation.TokenIsElevated != 0)
}
