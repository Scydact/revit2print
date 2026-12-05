// A smoke test of the app without a person at the window (no WebDriver for WebKitGTK here):
// `R2P_SELFTEST=script.js` runs the script in the page each time a page has loaded; it reports with
// `selftest_out` (printed on stdout) and ends the app with `selftest_exit`. `R2P_SAVE_DIR`
// saves without the dialog, into that folder. See desktop/selftest.js. Off unless set.

use tauri::AppHandle;

pub fn on() -> bool {
    std::env::var_os("R2P_SELFTEST").is_some()
}

/// Where a save goes without asking (R2P_SAVE_DIR), if set.
pub fn save_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("R2P_SAVE_DIR").map(Into::into)
}

/// Runs the script in the page each time a page has loaded (a script may reload the page or
/// go to another to test something else; it can tell where it is from `location`).
pub fn on_page_load<R: tauri::Runtime>(w: &tauri::Webview<R>, e: &tauri::webview::PageLoadPayload<'_>) {
    let Some(p) = std::env::var_os("R2P_SELFTEST") else { return };
    if !matches!(e.event(), tauri::webview::PageLoadEvent::Finished) {
        return;
    }
    let js = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("R2P_SELFTEST {p:?}: {e}"));
    // the models to test with: R2P_STL, and optionally R2P_3MF and R2P_BIG (a large model)
    let var = |k: &str| serde_json::Value::from(std::env::var(k).ok());
    let args = serde_json::json!({ "stl": var("R2P_STL"), "mf": var("R2P_3MF"), "big": var("R2P_BIG") });
    // after the page's own modules have run
    let js = format!("window.__R2P_TEST__ = {args};\nsetTimeout(() => {{\n{js}\n}}, 1500);");
    let _ = w.eval(&js);
}

#[tauri::command]
pub fn selftest_out(line: String) {
    println!("[selftest] {line}");
}

#[tauri::command]
pub fn selftest_exit(app: AppHandle, code: i32) {
    if on() {
        app.exit(code);
    }
}
