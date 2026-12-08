//! Links that leave the app open in the default browser instead of replacing the app's page.
//! The webview has no new-window handler, so the init script turns `target="_blank"` clicks and
//! `window.open` into plain navigations; `on_navigation` then cancels every external one and hands
//! its URL to macOS `open`.
use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Runtime, Url};

const INIT_SCRIPT: &str = r#"
(() => {
  const external = (href) => {
    try {
      const u = new URL(href, location.href);
      if (u.protocol === "mailto:") return true;
      return (u.protocol === "http:" || u.protocol === "https:") && u.origin !== location.origin;
    } catch { return false; }
  };
  const open = window.open.bind(window);
  window.open = (url, ...rest) => {
    if (url && external(String(url))) { location.assign(String(url)); return null; }
    return open(url, ...rest);
  };
  document.addEventListener("click", (e) => {
    const a = e.target instanceof Element ? e.target.closest("a[href]") : null;
    if (!a || e.defaultPrevented || !external(a.href)) return;
    e.preventDefault();
    location.assign(a.href);
  }, true);
})();
"#;

/// True for URLs that belong outside the app: mailto, and http(s) to any origin but the app's own (the
/// dev server). A local server such as http://127.0.0.1:3000 is still a website, not the app.
fn is_external(url: &Url, app_origins: &[Url]) -> bool {
    match url.scheme() {
        "mailto" => true,
        "http" | "https" => {
            !matches!(url.host_str(), Some("ipc.localhost" | "tauri.localhost")) && !app_origins.iter().any(|a| a.origin() == url.origin())
        }
        _ => false,
    }
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("external-links")
        .js_init_script(INIT_SCRIPT)
        .on_navigation(|webview, url| {
            // Only the dev server is an http(s) app origin; the bundled app is served from tauri://. Not the
            // webview's current URL: once a website has loaded, its own links would count as the app's.
            let app_origins: Vec<Url> = webview.config().build.dev_url.clone().into_iter().collect();
            let external = is_external(url, &app_origins);
            if !external {
                return true;
            }
            if let Err(e) = std::process::Command::new("open").arg(url.as_str()).spawn() {
                eprintln!("open {url}: {e}");
            }
            false
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::is_external;

    #[test]
    fn classifies_urls() {
        let prod: Vec<tauri::Url> = vec!["tauri://localhost/".parse().unwrap()];
        let dev: Vec<tauri::Url> = vec!["http://localhost:1420/#/home".parse().unwrap()];
        let ext = |s: &str, app: &[tauri::Url]| is_external(&s.parse().unwrap(), app);
        assert!(ext("https://github.com/x/y", &prod));
        assert!(ext("mailto:a@b.c", &prod));
        assert!(ext("http://127.0.0.1:3000/review", &prod));
        assert!(ext("http://localhost:3000/", &dev));
        assert!(!ext("tauri://localhost/#/item/1", &prod));
        assert!(!ext("http://localhost:1420/#/session/2", &dev));
        assert!(!ext("http://ipc.localhost/cmd", &prod));
        assert!(!ext("about:blank", &prod));
    }
}
