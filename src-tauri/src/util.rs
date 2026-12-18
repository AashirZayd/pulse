use serde::{Deserialize, Serialize};
use std::io::Read;
use std::process::{Command, Stdio};
use tauri::{AppHandle, Emitter};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub current: String,
    pub available: String,
    pub source: String,   // winget | windows_driver | npm | pip
    pub category: String,
    pub status: String,   // outdated | blocked
    #[serde(default)]
    pub unknown: bool,
    #[serde(default)]
    pub manufacturer: String,
}

/// Build a command that never flashes a console window.
pub fn cmd(program: &str) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

pub fn log(app: &AppHandle, s: impl Into<String>) {
    let _ = app.emit("log-line", s.into());
}

/// Safety guard shared by scanners and the updater. GPU / OS items are never touched.
pub fn is_blocked(id: &str, name: &str) -> bool {
    let id = id.to_lowercase();
    let name = name.to_lowercase();
    let hay = format!("{} {}", id, name);
    const DENY: [&str; 12] = [
        "nvidia", "geforce", "cuda", "physx", "radeon", "adrenalin", "graphics", "display driver",
        "intel arc", "intel iris", "wddm", "security intelligence",
    ];
    if DENY.iter().any(|d| hay.contains(d)) {
        return true;
    }
    id.starts_with("microsoft.windows") && !id.starts_with("microsoft.windowsterminal")
}

pub fn capture(mut c: Command) -> Result<(i32, String), String> {
    c.stdin(Stdio::null());
    let out = c.output().map_err(|e| e.to_string())?;
    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok((out.status.code().unwrap_or(-1), text))
}

/// Run a command, streaming each output line to the activity drawer. Returns exit code + stdout lines.
pub fn run_stream(app: &AppHandle, mut c: Command) -> Result<(i32, Vec<String>), String> {
    c.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let err = child.stderr.take().unwrap();
    let a2 = app.clone();
    let t = std::thread::spawn(move || pump(&a2, err));
    let out = child.stdout.take().unwrap();
    let lines = pump(app, out);
    let _ = t.join();
    let st = child.wait().map_err(|e| e.to_string())?;
    Ok((st.code().unwrap_or(-1), lines))
}

fn pump<R: Read>(app: &AppHandle, mut r: R) -> Vec<String> {
    let mut buf = [0u8; 4096];
    let mut acc: Vec<u8> = Vec::new();
    let mut lines = Vec::new();
    loop {
        match r.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                for &b in &buf[..n] {
                    if b == b'\n' || b == b'\r' {
                        flush(app, &mut acc, &mut lines);
                    } else {
                        acc.push(b);
                    }
                }
            }
        }
    }
    flush(app, &mut acc, &mut lines);
    lines
}

fn flush(app: &AppHandle, acc: &mut Vec<u8>, lines: &mut Vec<String>) {
    if acc.is_empty() {
        return;
    }
    let s = String::from_utf8_lossy(acc).trim().to_string();
    acc.clear();
    if s.is_empty() || !s.chars().any(|c| c.is_alphanumeric()) {
        return; // spinner / progress-bar noise
    }
    log(app, s.clone());
    if lines.len() < 400 {
        lines.push(s);
    }
}
