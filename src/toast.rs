//! The pages' notifications as Windows toasts of Dock Hub's own. The web view's default toast tells the program nothing when
//! it is clicked, and a page cannot bring a hidden native window up. So the program shows the toast, hears the click itself,
//! and passes it on to the page, which opens the chat or the event.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Notification;
use webview2_com::{CoTaskMemPWSTR, NotificationCloseRequestedEventHandler};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows::core::{HSTRING, IInspectable, PCWSTR, PWSTR, Result, w};

use crate::popup::Tab;
use crate::site;

/// The name Windows knows the toasts by. `scripts/uninstall.ps1` removes its key.
const ID: PCWSTR = w!("RustyDockHub");
/// Older toasts than this many are forgotten: a click on one does nothing.
const KEPT: usize = 64;

struct Toast {
    id: u32,
    tab: Tab,
    web: ICoreWebView2Notification,
    // (Windows tells of a click only as long as the toast is held)
    _shown: ToastNotification,
}

thread_local! {
    static LIVE: RefCell<VecDeque<Toast>> = const { RefCell::new(VecDeque::new()) };
    static LAST: Cell<u32> = const { Cell::new(0) };
}

/// Tells Windows the name that goes over the toasts. A program without a package needs this to show any.
pub fn register() {
    let name: Vec<u16> = "Dock Hub\0".encode_utf16().collect();
    let _ = unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, w!(r"Software\Classes\AppUserModelId\RustyDockHub"), w!("DisplayName"), REG_SZ.0, Some(name.as_ptr().cast()), (name.len() * 2) as u32)
    };
}

fn text(get: impl FnOnce(*mut PWSTR) -> Result<()>) -> String {
    let mut p = PWSTR::null();
    match get(&mut p) {
        Ok(()) => CoTaskMemPWSTR::from(p).to_string(),
        Err(_) => String::new(),
    }
}

/// Text as it may stand in the toast's XML.
fn escape(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\'' => "&apos;".into(),
            c => c.to_string(),
        })
        .collect()
}

fn xml(title: &str, body: &str, silent: bool) -> String {
    let audio = if silent { r#"<audio silent="true"/>"# } else { "" };
    format!(r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual>{audio}</toast>"#, escape(title), escape(body))
}

/// Shows a page's notification. `clicked` is called with the toast's number, on a thread of Windows' own.
pub fn show(tab: Tab, web: ICoreWebView2Notification, clicked: fn(u32)) -> Result<()> {
    let title = text(|p| unsafe { web.Title(p) });
    let body = text(|p| unsafe { web.Body(p) });
    let tag = text(|p| unsafe { web.Tag(p) });
    let mut silent = Default::default();
    unsafe { web.IsSilent(&mut silent)? };

    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(xml(&title, &body, silent.as_bool())))?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    let id = LAST.get().wrapping_add(1);
    LAST.set(id);
    // (a page's tag replaces its earlier notification, as in a browser; Windows takes 64 characters)
    if !tag.is_empty() {
        toast.SetTag(&HSTRING::from(tag.chars().take(64).collect::<String>()))?;
        toast.SetGroup(&HSTRING::from(if tab == Tab::Calendar { "calendar" } else { "whatsapp" }))?;
    }
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
        clicked(id);
        Ok(())
    }))?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from_wide(unsafe { ID.as_wide() }))?;
    notifier.Show(&toast)?;

    let (hide, shown) = (notifier.clone(), toast.clone());
    let closed = NotificationCloseRequestedEventHandler::create(Box::new(move |_, _| {
        let _ = hide.Hide(&shown);
        Ok(())
    }));
    let mut token = 0;
    unsafe {
        let _ = web.add_CloseRequested(&closed, &mut token);
        let shown = web.ReportShown();
        site::log(|| format!("reported shown: {shown:?}"));
    }
    LIVE.with_borrow_mut(|live| {
        live.push_back(Toast { id, tab, web, _shown: toast });
        if live.len() > KEPT {
            live.pop_front();
        }
    });
    Ok(())
}

/// A toast has been clicked: the page hears of it, and the tab it belongs to is returned.
pub fn clicked(id: u32) -> Option<Tab> {
    let (tab, web) = LIVE.with_borrow(|live| live.iter().find(|t| t.id == id).map(|t| (t.tab, t.web.clone())))?;
    let reported = unsafe { web.ReportClicked() };
    site::log(|| format!("reported clicked: {reported:?}"));
    Some(tab)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pages_words_cannot_break_out_of_the_toast() {
        let made = xml("<a>&\"'", "x\u{0}\ny", true);
        assert!(made.contains("<text>&lt;a&gt;&amp;&quot;&apos;</text><text>x\ny</text>") && made.contains("silent"));
        assert!(!xml("a", "b", false).contains("audio"));
        let document = XmlDocument::new().unwrap();
        document.LoadXml(&HSTRING::from(made)).expect("well formed");
    }
}
