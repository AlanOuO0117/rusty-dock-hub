// Dock Hub: run in each document of both web views (Google Calendar, WhatsApp Web) before its own scripts. It changes little of
// them: thin scrollbars, no ads for WhatsApp's desktop app, and the keys and the file picker told to the panel. It reads nothing.
(() => {
  "use strict";
  if (window.top !== window || window.__dockHub) return;
  window.__dockHub = true;
  const hub = window.chrome && window.chrome.webview;
  if (!hub) return;
  const send = m => { try { hub.postMessage(m); } catch { /* the panel has gone */ } };
  const whatsapp = location.hostname === "web.whatsapp.com";

  // ---- Look. Only rules that do nothing where what they name is missing.
  const css = `
    ::-webkit-scrollbar { width: 6px; height: 6px; }
    ::-webkit-scrollbar-track, ::-webkit-scrollbar-corner { background: transparent; }
    ::-webkit-scrollbar-thumb { background: rgba(127, 127, 127, .38); border-radius: 3px; }
    ::-webkit-scrollbar-thumb:hover { background: rgba(127, 127, 127, .6); }
  ` + (whatsapp ? `
    html, body { min-width: 0 !important; min-height: 0 !important; overflow: hidden; }
    #app, #app > div { min-width: 0 !important; }
    a[href*="whatsapp.com/download"], a[href*="apps.microsoft.com"], a[href*="get.microsoft.com"],
    a[href*="ms-windows-store:"], a[href*="itunes.apple.com"], a[href*="apps.apple.com"] { display: none !important; }
  ` : "");
  // (a sheet made here, not a <style> element: a page's content security policy can refuse those)
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(css);
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];

  // ---- Keys. While an input method is composing, every key is its own.
  let composing = false;
  addEventListener("compositionstart", () => { composing = true; send({ cmd: "composing", on: true }); }, true);
  addEventListener("compositionend", () => { composing = false; send({ cmd: "composing", on: false }); }, true);
  const editable = el => !!el && (el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName));
  // (WhatsApp keeps its empty message box focused: there Esc still closes the panel, unless the box has text)
  const filled = el => editable(el) && (!whatsapp || String(el.value ?? el.textContent ?? "").trim() !== "");
  // (menus, dialogs, pickers and the photo viewer: WhatsApp closes those with Esc itself)
  const layer = '[role="dialog"], [role="menu"], [aria-modal="true"], [data-animate-modal-popup], [data-animate-dropdown-item]';
  const layered = () => [...document.querySelectorAll(layer)].some(el => el.getClientRects().length > 0);
  let busy = false;
  addEventListener("keydown", e => {
    busy = e.isComposing || e.keyCode === 229 || composing || filled(document.activeElement) || layered();
    if (!busy && e.key === "Tab" && e.ctrlKey) {
      e.preventDefault();
      e.stopImmediatePropagation();
      send({ cmd: "next_tab" });
    }
  }, true);
  // Esc goes to the panel last, and only when WhatsApp had nothing of its own to close with it.
  addEventListener("keydown", e => {
    if (e.key === "Escape" && !busy && !e.defaultPrevented) send({ cmd: "escape" });
  });

  // ---- The file picker: its dialog takes the front, and the panel must wait for it.
  // (the page hears nothing while the dialog is open: the focus, or a press on the page, says that it has gone)
  let open = false;
  const done = () => { if (open) { open = false; send({ cmd: "picking", on: false }); } };
  addEventListener("focus", done);
  addEventListener("pointerdown", done, true);
  const picking = () => { open = true; send({ cmd: "picking", on: true }); };
  const isFile = el => el instanceof HTMLInputElement && el.type === "file";
  for (const name of ["click", "showPicker"]) {
    const own = HTMLInputElement.prototype[name];
    if (typeof own !== "function") continue;
    HTMLInputElement.prototype[name] = function (...args) {
      if (isFile(this)) picking();
      return own.apply(this, args);
    };
  }
  addEventListener("click", e => { if (isFile(e.target)) picking(); }, true);
  for (const name of ["showOpenFilePicker", "showSaveFilePicker", "showDirectoryPicker"]) {
    const own = window[name];
    if (typeof own !== "function") continue;
    window[name] = function (...args) { picking(); return own.apply(this, args); };
  }

  // ---- Notifications. The program shows them and passes a click on to the page. These two cover what it cannot see: the
  // web view's own toast, where the program could not show one, and a notification shown through a service worker.
  const Native = window.Notification;
  if (typeof Native === "function") {
    const open = () => send({ cmd: "open_tab", tab: whatsapp ? "whatsapp" : "calendar" });
    window.Notification = new Proxy(Native, {
      construct(target, args) {
        const notification = Reflect.construct(target, args);
        notification.addEventListener("click", open);
        return notification;
      },
      // (its own `permission` and `requestPermission` want to be called on the real one)
      get(target, name) {
        const value = Reflect.get(target, name);
        return typeof value === "function" ? value.bind(target) : value;
      },
    });
    // (a page's call to its service worker's registration: shown as an ordinary notification, which the program hears of)
    const worker = window.ServiceWorkerRegistration;
    if (worker) {
      worker.prototype.showNotification = function (title, options) {
        const { actions, ...plain } = options || {};
        new window.Notification(title, plain);
        return Promise.resolve();
      };
    }
  }

  // ---- What the panel says: it fades the page in step with itself. (The tone reaches the page as `prefers-color-scheme`.)
  hub.addEventListener("message", e => {
    const m = e.data || {};
    if (m.type === "show" || m.type === "hide") {
      const root = document.documentElement;
      root.style.transition = `opacity ${Number(m.ms) || 0}ms ease`;
      root.style.opacity = m.type === "hide" ? "0" : "";
    }
  });

  const ready = () => send({ cmd: "ready" });
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", ready, { once: true });
  else ready();
})();
