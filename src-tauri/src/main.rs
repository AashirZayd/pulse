#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod scan;
mod update;
mod util;

use serde::Serialize;
use serde_json::{json, Value};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use util::*;

#[derive(Serialize)]
struct Env { online: bool, ssid: String, admin: bool }

fn progress(app: &AppHandle, label: &str, pct: u32) {
    let _ = app.emit("scan-progress", json!({ "label": label, "pct": pct }));
}

#[tauri::command]
async fn check_environment() -> Result<Env, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let online = ["1.1.1.1:443", "8.8.8.8:443"].iter().any(|a| {
            a.parse::<SocketAddr>().ok()
                .map(|sa| TcpStream::connect_timeout(&sa, Duration::from_millis(1500)).is_ok())
                .unwrap_or(false)
        });
        let mut ssid = String::new();
        if let Ok((_, t)) = capture({ let mut c = cmd("netsh"); c.args(["wlan", "show", "interfaces"]); c }) {
            for l in t.lines() {
                let l = l.trim();
                if l.starts_with("SSID") {
                    if let Some((_, v)) = l.split_once(':') { ssid = v.trim().to_string(); break; }
                }
            }
        }
        let admin = capture(cmd("fltmc")).map(|(c, _)| c == 0).unwrap_or(false);
        Env { online, ssid, admin }
    }).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn scan_system(app: AppHandle, dry_run: bool) -> Result<Vec<Item>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if dry_run {
            progress(&app, "Dry run: loading sample data", 60);
            log(&app, "[dry-run] using sample data, nothing on this PC is read or changed");
            std::thread::sleep(Duration::from_millis(900));
            return scan::mock();
        }
        let mut all = Vec::new();
        progress(&app, "Scanning apps and dev tools (WinGet)", 8);
        all.extend(scan::winget(&app));
        progress(&app, "Scanning global npm packages", 40);
        all.extend(scan::npm(&app));
        progress(&app, "Scanning global pip packages", 55);
        all.extend(scan::pip(&app));
        progress(&app, "Searching hardware drivers (can take a few minutes)", 65);
        all.extend(scan::drivers(&app));
        progress(&app, "Done", 100);
        all
    }).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn start_updates(app: AppHandle, items: Vec<Item>, restore: bool, dry_run: bool) {
    std::thread::spawn(move || update::run_batch(app, items, restore, dry_run));
}

fn config_path() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_else(|_| ".".into())).join("Pulse").join("config.json")
}

#[tauri::command]
fn load_config() -> Value {
    std::fs::read_to_string(config_path()).ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({}))
}

#[tauri::command]
fn save_config(value: Value) -> Result<(), String> {
    let p = config_path();
    if let Some(d) = p.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
    std::fs::write(p, serde_json::to_string_pretty(&value).unwrap()).map_err(|e| e.to_string())
}

#[tauri::command]
fn export_report(contents: String, ext: String) -> Result<String, String> {
    let ext = if ext == "json" { "json" } else { "md" };
    let dir = PathBuf::from(std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into())).join("Documents").join("Pulse");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let file = dir.join(format!("pulse-report-{stamp}.{ext}"));
    std::fs::write(&file, contents).map_err(|e| e.to_string())?;
    Ok(file.to_string_lossy().to_string())
}

#[tauri::command]
fn reveal_file(path: String) {
    let _ = cmd("explorer").arg(format!("/select,{path}")).spawn();
}

#[tauri::command]
fn open_url(url: String) {
    const OK: [&str; 2] = ["https://github.com/AashirZayd/", "https://www.linkedin.com/"];
    let safe = url.chars().all(|c| c.is_ascii_alphanumeric() || "-._~:/?#@!$'()*+,;=%".contains(c));
    if safe && OK.iter().any(|p| url.starts_with(p)) {
        let _ = cmd("rundll32").args(["url.dll,FileProtocolHandler", &url]).spawn();
    }
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            check_environment, scan_system, start_updates, load_config, save_config, export_report, reveal_file, open_url
        ])
        .run(tauri::generate_context!())
        .expect("error while running Pulse");
}
