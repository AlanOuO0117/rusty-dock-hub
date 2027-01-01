//! The web views on the panel's glass: WebView2s in child windows under the native header. Each keeps its own site and sends other
//! links to the browser.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, CoTaskMemPWSTR, CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DocumentTitleChangedEventHandler, NavigationCompletedEventHandler, NavigationStartingEventHandler, NewWindowRequestedEventHandler, NotificationReceivedEventHandler,
    PermissionRequestedEventHandler, ProcessFailedEventHandler, WebMessageReceivedEventHandler,
};
use windows::Win32::Foundation::{E_FAIL, HWND, RECT};
use crate::site::{self, Navigation};
use windows::core::{Error, HSTRING, Interface, PWSTR, Result};

pub struct Host {
    controller: ICoreWebView2Controller,
    view: ICoreWebView2,
    /// The browser process: its date pickers, lists and file dialogs are windows of its own.
    pub browser: u32,
    shown: Cell<bool>,
    bounds: Cell<RECT>,
    dark: Cell<Option<bool>>,
}

/// What it shows first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Load {
    /// A page of ours, built into the program.
    Html(String),
    Url(String),
}

pub struct Options {
    pub load: Load,
    /// Run in every document before its own scripts.
    pub script: Option<&'static str>,
    /// The browser's own right-click menu (copy, paste, spelling).
    pub menus: bool,
    pub zoom: f64,
}

pub type Notify = Box<dyn Fn(ICoreWebView2Notification) -> bool>;

/// Whether the view's first page is not coming: its loading failed, or it was sent somewhere it may not go. A load that is
/// cancelled by another one that follows it has not failed.
fn gave_up(arrived: bool, ok: bool, cancelled: bool, turned_away: bool) -> bool {
    !arrived && !ok && (!cancelled || turned_away)
}

/// A yes or no about an address.
pub type Links = Box<dyn Fn(&str) -> bool>;
/// Whether the view may follow a navigation.
pub type Leaves = Box<dyn Fn(&Navigation) -> bool>;
/// What the page at an address gets when it asks for a permission.
pub type Grants = Box<dyn Fn(&str, COREWEBVIEW2_PERMISSION_KIND) -> COREWEBVIEW2_PERMISSION_STATE>;

/// What the host tells, and asks.
pub struct Events {
    /// The page's messages (JSON).
    pub message: Box<dyn Fn(String)>,
    /// The browser has gone away.
    pub lost: Box<dyn Fn()>,
    /// Whether it may go to an address after its first document. Without it, it never leaves that.
    pub leave: Option<Leaves>,
    /// A link that asks for a window of its own: no window opens. Whether the view goes there itself instead.
    pub window: Option<Links>,
    /// The document's title has changed.
    pub title: Option<Box<dyn Fn(String)>>,
    /// What the page at an address gets when it asks for a permission. Without it, the runtime asks the user as it does by default.
    pub allow: Option<Grants>,
    /// A page's notification. Whether it has been shown: if not, the web view shows its own.
    pub notify: Option<Notify>,
    /// The first page could not be loaded.
    pub failed: Option<Box<dyn Fn()>>,
}

impl Events {
    pub fn new(message: Box<dyn Fn(String)>, lost: Box<dyn Fn()>) -> Events {
        Events { message, lost, leave: None, window: None, title: None, allow: None, notify: None, failed: None }
    }
}

/// Makes the web view in `parent` and loads into it. Returns at once; `done` gets it later, on this thread.
pub fn start(parent: HWND, data: &Path, language: &str, options: Options, events: Events, done: impl FnOnce(Result<Host>) + 'static) -> Result<()> {
    let environment_options = CoreWebView2EnvironmentOptions::default();
    unsafe { environment_options.set_language(language.into()) };
    let environment_options: ICoreWebView2EnvironmentOptions = environment_options.into();
    let ready = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, environment| {
        let Some(environment) = environment.filter(|_| result.is_ok()) else {
            done(Err(result.err().unwrap_or(E_FAIL.into())));
            return Ok(());
        };
        let done = Cell::new(Some(done));
        let made = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
            let host = result.and_then(|()| Host::new(controller.ok_or(Error::from(E_FAIL))?, options, events));
            if let Some(done) = done.take() {
                done(host);
            }
            Ok(())
        }));
        unsafe { environment.CreateCoreWebView2Controller(parent, &made) }
    }));
    unsafe { CreateCoreWebView2EnvironmentWithOptions(None, &HSTRING::from(data), &environment_options, &ready) }
}

/// Text the web view has allocated for the caller.
fn text(get: impl FnOnce(*mut PWSTR) -> Result<()>) -> Result<String> {
    let mut p = PWSTR::null();
    get(&mut p)?;
    Ok(CoTaskMemPWSTR::from(p).to_string())
}

fn go(view: &ICoreWebView2, load: &Load) -> Result<()> {
    unsafe {
        match load {
            Load::Html(page) => view.NavigateToString(&HSTRING::from(page.as_str())),
            Load::Url(url) => view.Navigate(&HSTRING::from(url.as_str())),
        }
    }
}

impl Host {
    fn new(controller: ICoreWebView2Controller, options: Options, events: Events) -> Result<Host> {
        unsafe {
            controller.cast::<ICoreWebView2Controller2>()?.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 0, R: 0, G: 0, B: 0 })?;
            controller.SetIsVisible(false)?;
            if options.zoom != 1.0 {
                controller.SetZoomFactor(options.zoom)?;
            }
            let view = controller.CoreWebView2()?;
            let settings = view.Settings()?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetAreDefaultContextMenusEnabled(options.menus)?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetIsStatusBarEnabled(false)?;
            settings.SetIsZoomControlEnabled(false)?;
            settings.SetIsBuiltInErrorPageEnabled(false)?;
            // (no reload, print or find; copy and paste stay)
            settings.cast::<ICoreWebView2Settings3>()?.SetAreBrowserAcceleratorKeysEnabled(false)?;
            let saving = settings.cast::<ICoreWebView2Settings4>()?;
            saving.SetIsGeneralAutofillEnabled(false)?;
            saving.SetIsPasswordAutosaveEnabled(false)?;

            let mut token = 0;
            let Events { message, lost, leave, window, title, allow, notify, failed } = events;
            view.add_WebMessageReceived(
                &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        message(text(|p| args.WebMessageAsJson(p))?);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            // The first address always loads; after it, only where `leave` lets it go.
            let started = Cell::new(false);
            let arrived = Rc::new(Cell::new(false));
            let turned_away = Rc::new(Cell::new(false));
            let (there, away) = (arrived.clone(), turned_away.clone());
            view.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |sender, args| {
                    if started.replace(true)
                        && let Some(args) = args
                    {
                        let uri = text(|p| args.Uri(p))?;
                        let from = match sender {
                            Some(view) => text(|p| view.Source(p))?,
                            None => String::new(),
                        };
                        let (mut redirected, mut user_initiated) = Default::default();
                        args.IsRedirected(&mut redirected)?;
                        args.IsUserInitiated(&mut user_initiated)?;
                        let (redirected, user_initiated) = (redirected.as_bool(), user_initiated.as_bool());
                        let nav = Navigation { url: &uri, from: &from, redirected, user_initiated, loaded: there.get() };
                        let stays = leave.as_ref().is_some_and(|leave| leave(&nav));
                        site::log(|| format!("navigate {} redirected={redirected} user={user_initiated} {}", site::bare(&uri), if stays { "stays" } else { "cancelled" }));
                        if !stays {
                            away.set(true);
                            args.SetCancel(true)?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            view.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
                    if let (Some(view), Some(args)) = (sender, args) {
                        let mut ok = Default::default();
                        args.IsSuccess(&mut ok)?;
                        let mut status = COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN;
                        args.WebErrorStatus(&mut status)?;
                        let at = text(|p| view.Source(p))?;
                        site::log(|| format!("completed {} ok={} status={}", site::bare(&at), ok.as_bool(), status.0));
                        let cancelled = status == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED;
                        if gave_up(arrived.get(), ok.as_bool(), cancelled, turned_away.replace(false))
                            && let Some(failed) = &failed
                        {
                            failed();
                        }
                        // (our own note covers a first page that fails; after it, the browser's error page, which has a retry
                        // button, beats a blank panel)
                        if ok.as_bool() && !arrived.replace(true) {
                            view.Settings()?.SetIsBuiltInErrorPageEnabled(true)?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            view.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(move |sender, args| {
                    if let Some(args) = args {
                        args.SetHandled(true)?;
                        let uri = text(|p| args.Uri(p))?;
                        site::log(|| format!("new window {}", site::bare(&uri)));
                        if window.as_ref().is_some_and(|window| window(&uri))
                            && let Some(view) = sender
                        {
                            view.Navigate(&HSTRING::from(uri))?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            if let Some(title) = title {
                view.add_DocumentTitleChanged(
                    &DocumentTitleChangedEventHandler::create(Box::new(move |sender, _| {
                        if let Some(view) = sender {
                            title(text(|p| view.DocumentTitle(p))?);
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            }
            if let Some(allow) = allow {
                view.add_PermissionRequested(
                    &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            let uri = text(|p| args.Uri(p))?;
                            let mut kind = COREWEBVIEW2_PERMISSION_KIND_UNKNOWN_PERMISSION;
                            args.PermissionKind(&mut kind)?;
                            args.SetState(allow(&uri, kind))?;
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            }
            // (a runtime too old to hand them over shows them itself)
            if let Some(notify) = notify
                && let Ok(view) = view.cast::<ICoreWebView2_24>()
            {
                view.add_NotificationReceived(
                    &NotificationReceivedEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            // (handled first: the reports that the toast is shown and clicked count only then)
                            args.SetHandled(true)?;
                            if !notify(args.Notification()?) {
                                args.SetHandled(false)?;
                            }
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            }
            view.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |_, _| {
                    lost();
                    Ok(())
                })),
                &mut token,
            )?;
            let mut browser = 0;
            view.BrowserProcessId(&mut browser)?;
            match options.script {
                // (it loads once the script is in place, so that the first document has it too)
                Some(script) => {
                    let first = view.clone();
                    let load = options.load;
                    view.AddScriptToExecuteOnDocumentCreated(
                        &HSTRING::from(script),
                        &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, _| go(&first, &load))),
                    )?;
                }
                None => go(&view, &options.load)?,
            }
            Ok(Host { controller, view, browser, shown: Cell::new(false), bounds: Cell::new(RECT::default()), dark: Cell::new(None) })
        }
    }

    /// Puts the view at `bounds` in its parent, and shows or hides it. A hidden one costs no drawing, and keeps its page.
    pub fn place(&self, bounds: RECT, shown: bool) {
        unsafe {
            if self.bounds.replace(bounds) != bounds {
                let _ = self.controller.SetBounds(bounds);
            }
            if self.shown.replace(shown) != shown {
                let _ = self.controller.SetIsVisible(shown);
            }
        }
    }

    pub fn shown(&self) -> bool {
        self.shown.get()
    }

    /// The parent has moved: the view's own windows (lists, date pickers) open at the new place.
    pub fn moved(&self) {
        let _ = unsafe { self.controller.NotifyParentWindowPositionChanged() };
    }

    pub fn focus(&self) {
        let _ = unsafe { self.controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
    }

    pub fn tell(&self, json: &str) {
        let _ = unsafe { self.view.PostWebMessageAsJson(&HSTRING::from(json)) };
    }

    /// Reads the current `document.title` directly from WebView2 so unread counts never stay stale.
    pub fn document_title(&self) -> Option<String> {
        text(|p| unsafe { self.view.DocumentTitle(p) }).ok()
    }

    /// The tone its pages see as `prefers-color-scheme`, which WhatsApp's own "system default" theme follows.
    pub fn scheme(&self, dark: bool) {
        if self.dark.replace(Some(dark)) == Some(dark) {
            return;
        }
        let scheme = if dark { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK } else { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT };
        if let Ok(profile) = self.view.cast::<ICoreWebView2_13>().and_then(|v| unsafe { v.Profile() }) {
            let _ = unsafe { profile.SetPreferredColorScheme(scheme) };
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = unsafe { self.controller.Close() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_first_page_that_is_turned_away_is_a_failure_and_not_a_wait_for_ever() {
        assert!(gave_up(false, false, true, true), "redirected somewhere it may not go");
        assert!(gave_up(false, false, false, false), "no connection");
        assert!(!gave_up(false, false, true, false), "another load has taken its place");
        assert!(!gave_up(false, true, false, false), "it has arrived");
        assert!(!gave_up(true, false, true, true), "a link that left the page, later on");
    }
}
