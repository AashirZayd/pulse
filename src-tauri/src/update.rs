use crate::scan::{ps_file, write_ps};
use crate::util::*;
use serde_json::json;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

const DRIVER_INSTALL: &str = r##"param([string]$Id)
$ErrorActionPreference='Stop'
$deny='(?i)(NVIDIA|GeForce|Display|Graphics|Radeon|VGA|WDDM|\bIris\b|\bArc\b)'
try{
$s=New-Object -ComObject Microsoft.Update.Session
$r=$s.CreateUpdateSearcher().Search("UpdateID='$Id'")
if($r.Updates.Count -eq 0){Write-Output 'RESULT:notfound';exit 3}
$u=$r.Updates.Item(0)
if("$($u.Title) $($u.DriverClass) $($u.DriverManufacturer)" -match $deny){Write-Output 'RESULT:blocked-gpu';exit 4}
if(-not $u.EulaAccepted){$u.AcceptEula()}
$c=New-Object -ComObject Microsoft.Update.UpdateColl
[void]$c.Add($u)
Write-Output "Downloading $($u.Title)"
$d=$s.CreateUpdateDownloader();$d.Updates=$c;$dr=$d.Download()
if($dr.ResultCode -ne 2){Write-Output "RESULT:download-failed:$($dr.ResultCode)";exit 5}
Write-Output 'Installing driver...'
$i=$s.CreateUpdateInstaller();$i.Updates=$c;$ir=$i.Install()
Write-Output "RESULT:$($ir.ResultCode):$($ir.RebootRequired)"
if($ir.ResultCode -eq 2){exit 0}else{exit 6}
}catch{Write-Output "ERROR: $($_.Exception.Message)";exit 1}
"##;

fn status(app: &AppHandle, id: &str, st: &str, err: Option<String>, reboot: bool) {
    let _ = app.emit("item-status", json!({ "id": id, "status": st, "error": err, "reboot": reboot }));
}

fn safe_pkg(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.@/".contains(c))
}

pub fn restore_point(app: &AppHandle) {
    log(app, "> Creating system restore point");
    let mut c = cmd("powershell");
    c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command",
        "Checkpoint-Computer -Description 'Pulse Auto-Backup Before Updates' -RestorePointType MODIFY_SETTINGS -ErrorAction Stop"]);
    match run_stream(app, c) {
        Ok((0, _)) => log(app, "Restore point step finished"),
        Ok(_) | Err(_) => log(app, "Restore point skipped (System Protection off, or one already made in the last 24h). Continuing."),
    }
}

fn update_one(app: &AppHandle, it: &Item, dry: bool) -> (bool, Option<String>, bool) {
    if dry {
        log(app, format!("[dry-run] updating {} {} -> {}", it.name, it.current, it.available));
        for step in ["Downloading", "Verifying", "Installing"] {
            std::thread::sleep(Duration::from_millis(450));
            log(app, format!("[dry-run] {step}..."));
        }
        if it.id == "mock.fail" { return (false, Some("Installer exited with code 1603 (mock)".into()), false); }
        return (true, None, it.source == "windows_driver");
    }
    match it.source.as_str() {
        "winget" => {
            let mut c = cmd("winget");
            c.args(["upgrade", "--id", &it.id, "--exact", "--silent", "--accept-package-agreements",
                "--accept-source-agreements", "--disable-interactivity"]);
            match run_stream(app, c) {
                Ok((0, _)) => (true, None, false),
                Ok((3010, _)) => (true, None, true),
                Ok((code, lines)) => (false, Some(format!("Exit code {code}. {}", lines.last().cloned().unwrap_or_default())), false),
                Err(e) => (false, Some(e), false),
            }
        }
        "windows_driver" => {
            if !it.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return (false, Some("Invalid update id".into()), false);
            }
            let Ok(path) = write_ps("pulse_install.ps1", DRIVER_INSTALL) else {
                return (false, Some("Could not write helper script".into()), false);
            };
            match run_stream(app, ps_file(&path, &["-Id", &it.id])) {
                Ok((0, lines)) => {
                    let reboot = lines.iter().any(|l| l.starts_with("RESULT:") && l.to_lowercase().ends_with("true"));
                    (true, None, reboot)
                }
                Ok((code, lines)) => (false, Some(format!("Driver install failed ({code}). {}", lines.last().cloned().unwrap_or_default())), false),
                Err(e) => (false, Some(e), false),
            }
        }
        "npm" | "pip" => {
            if !safe_pkg(&it.name) { return (false, Some("Invalid package name".into()), false); }
            let mut c = cmd("cmd");
            if it.source == "npm" {
                c.args(["/C", "npm", "install", "-g", &format!("{}@latest", it.name)]);
            } else {
                c.args(["/C", "pip", "install", "--upgrade", &it.name]);
            }
            match run_stream(app, c) {
                Ok((0, _)) => (true, None, false),
                Ok((code, lines)) => (false, Some(format!("Exit code {code}. {}", lines.last().cloned().unwrap_or_default())), false),
                Err(e) => (false, Some(e), false),
            }
        }
        other => (false, Some(format!("Unknown source {other}")), false),
    }
}

pub fn run_batch(app: AppHandle, items: Vec<Item>, restore: bool, dry: bool) {
    let start = Instant::now();
    let mut reboot_any = false;
    if restore {
        if dry { log(&app, "[dry-run] would create a system restore point"); } else { restore_point(&app); }
    }
    // Sequential on purpose: parallel installers collide on the Windows Installer mutex.
    for it in items.iter() {
        if it.status == "blocked" || is_blocked(&it.id, &it.name) {
            log(&app, format!("Safety guard: skipped {}", it.name));
            status(&app, &it.id, "blocked", None, false);
            continue;
        }
        log(&app, format!("=== {} ({} -> {}) ===", it.name, it.current, it.available));
        status(&app, &it.id, "updating", None, false);
        let (ok, err, reboot) = update_one(&app, it, dry);
        if ok {
            reboot_any |= reboot;
            status(&app, &it.id, "updated", None, reboot);
        } else {
            log(&app, format!("FAILED: {}", err.clone().unwrap_or_default()));
            status(&app, &it.id, "failed", err, false);
        }
    }
    let _ = app.emit("batch-complete", json!({ "reboot": reboot_any, "secs": start.elapsed().as_secs() }));
}
