use crate::util::*;
use serde_json::Value;
use std::io::Write;
use tauri::AppHandle;

const DEV_HINTS: [&str; 22] = [
    "git", "node", "python", "rust", "golang", "go.go", "docker", "vscode", "visualstudiocode",
    "jetbrains", "cmake", "java", "jdk", "powershell", "kubernetes", "github.cli", "terraform",
    "postman", "npm", "yarn", "pnpm", "bun",
];

fn winget_category(id: &str) -> &'static str {
    let l = id.to_lowercase();
    if DEV_HINTS.iter().any(|h| l.contains(h)) { "Dev Tool" } else { "Application" }
}

fn clean_ver(s: &str) -> String {
    s.trim().trim_start_matches(['<', '>', '~']).trim().to_string()
}

fn slice(chars: &[char], a: usize, b: usize) -> String {
    let end = b.min(chars.len());
    if a >= end { return String::new(); }
    chars[a..end].iter().collect::<String>().trim().to_string()
}

pub fn parse_winget(text: &str) -> Vec<Item> {
    // Progress spinners are separated by \r; the real content is the last non-empty segment.
    let lines: Vec<String> = text
        .split('\n')
        .map(|l| l.rsplit('\r').find(|s| !s.trim().is_empty()).unwrap_or("").to_string())
        .collect();
    let hi = match lines.iter().position(|l| l.contains("Id") && l.contains("Version") && l.contains("Available")) {
        Some(i) => i,
        None => return vec![],
    };
    let header = &lines[hi];
    let id_i = header.find("Id").unwrap_or(0);
    let ver_i = header.find("Version").unwrap_or(0);
    let av_i = header.find("Available").unwrap_or(0);
    let src_i = header.find("Source").unwrap_or(usize::MAX);
    let mut items = Vec::new();
    for l in lines.iter().skip(hi + 2) {
        let t = l.trim();
        if t.is_empty() || t.to_lowercase().contains("upgrade") && t.to_lowercase().contains("available") {
            break;
        }
        let c: Vec<char> = l.chars().collect();
        if c.len() <= av_i { continue; }
        let name = slice(&c, 0, id_i);
        let id = slice(&c, id_i, ver_i);
        let cur = slice(&c, ver_i, av_i);
        let avail = slice(&c, av_i, src_i);
        if id.is_empty() || avail.is_empty() { continue; }
        let unknown = cur.is_empty() || cur.to_lowercase().contains("unknown");
        let blocked = is_blocked(&id, &name);
        items.push(Item {
            category: winget_category(&id).into(),
            id, name,
            current: if unknown { "unknown".into() } else { clean_ver(&cur) },
            available: clean_ver(&avail),
            source: "winget".into(),
            status: if blocked { "blocked" } else { "outdated" }.into(),
            unknown,
            manufacturer: String::new(),
        });
    }
    items
}

pub fn winget(app: &AppHandle) -> Vec<Item> {
    log(app, "> winget upgrade --include-unknown");
    let mut c = cmd("winget");
    c.args(["upgrade", "--include-unknown", "--accept-source-agreements", "--disable-interactivity"]);
    match capture(c) {
        Ok((_, text)) => {
            let items = parse_winget(&text);
            log(app, format!("WinGet: {} package(s) with updates", items.len()));
            items
        }
        Err(e) => { log(app, format!("WinGet unavailable: {e}")); vec![] }
    }
}

fn mk(source: &str, name: &str, cur: &str, latest: &str) -> Item {
    Item {
        id: format!("{source}:{name}"), name: name.into(), current: cur.into(), available: latest.into(),
        source: source.into(), category: "Dev Tool".into(), status: "outdated".into(),
        unknown: false, manufacturer: String::new(),
    }
}

pub fn npm(app: &AppHandle) -> Vec<Item> {
    let mut c = cmd("cmd");
    c.args(["/C", "npm", "outdated", "-g", "--json"]);
    let Ok((_, text)) = capture(c) else { return vec![] };
    let Some(s) = text.find('{') else { log(app, "npm: not found or nothing outdated"); return vec![] };
    let e = text.rfind('}').unwrap_or(0);
    if e < s { return vec![]; }
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text[s..=e]) else { return vec![] };
    let items: Vec<Item> = map.iter().map(|(k, v)| {
        mk("npm", k, v["current"].as_str().unwrap_or("?"), v["latest"].as_str().unwrap_or("?"))
    }).collect();
    log(app, format!("npm: {} outdated global package(s)", items.len()));
    items
}

pub fn pip(app: &AppHandle) -> Vec<Item> {
    let mut c = cmd("cmd");
    c.args(["/C", "pip", "list", "--outdated", "--format=json", "--disable-pip-version-check"]);
    let Ok((_, text)) = capture(c) else { return vec![] };
    let Some(s) = text.find('[') else { log(app, "pip: not found"); return vec![] };
    let e = text.rfind(']').unwrap_or(0);
    if e < s { return vec![]; }
    let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&text[s..=e]) else { return vec![] };
    let items: Vec<Item> = arr.iter().map(|v| {
        mk("pip", v["name"].as_str().unwrap_or("?"), v["version"].as_str().unwrap_or("?"), v["latest_version"].as_str().unwrap_or("?"))
    }).collect();
    log(app, format!("pip: {} outdated package(s)", items.len()));
    items
}

const DRIVER_SCAN: &str = r##"$ErrorActionPreference='Stop'
try{
$s=New-Object -ComObject Microsoft.Update.Session
$r=$s.CreateUpdateSearcher().Search("IsInstalled=0 and Type='Driver'")
$allow='^(Net|Bluetooth|MEDIA|AudioEndpoint|HIDClass|Keyboard|Mouse|System|USB|SCSIAdapter|HDC)$'
$deny='(?i)(NVIDIA|GeForce|Display|Graphics|Radeon|VGA|WDDM|\bIris\b|\bArc\b)'
$out=@()
foreach($u in $r.Updates){
  $cls=[string]$u.DriverClass; $mf=[string]$u.DriverManufacturer
  $bad=(("$($u.Title) $cls $mf" -match $deny) -or ($u.Title -match '(?i)defender|security intelligence'))
  if(-not $bad -and -not ($cls -match $allow)){continue}
  $ver=''; if($u.DriverVerDate){$ver=$u.DriverVerDate.ToString('yyyy-MM-dd')}
  $out+=[pscustomobject]@{id=$u.Identity.UpdateID;name=$u.Title;manufacturer=$mf;driver_class=$cls;version=$ver;blocked=[bool]$bad}
}
ConvertTo-Json -InputObject @($out) -Compress
}catch{Write-Output "ERROR: $($_.Exception.Message)";exit 1}
"##;

pub fn write_ps(name: &str, body: &str) -> Result<String, String> {
    let p = std::env::temp_dir().join(name);
    let mut f = std::fs::File::create(&p).map_err(|e| e.to_string())?;
    f.write_all(&[0xEF, 0xBB, 0xBF]).map_err(|e| e.to_string())?; // BOM so PowerShell reads UTF-8
    f.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
    Ok(p.to_string_lossy().to_string())
}

pub fn ps_file(path: &str, extra: &[&str]) -> std::process::Command {
    let mut c = cmd("powershell");
    c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", path]);
    c.args(extra);
    c
}

fn driver_category(class: &str) -> &'static str {
    match class {
        "Net" => "Network Driver",
        "Bluetooth" => "Bluetooth Driver",
        "MEDIA" | "AudioEndpoint" => "Audio Driver",
        "HIDClass" | "Keyboard" | "Mouse" => "HID/Keyboard",
        "System" => "Chipset",
        "USB" => "USB Driver",
        _ => "Storage Driver",
    }
}

pub fn drivers(app: &AppHandle) -> Vec<Item> {
    log(app, "> Windows Update Agent: searching hardware drivers (this can take a few minutes)");
    let Ok(path) = write_ps("pulse_scan.ps1", DRIVER_SCAN) else { return vec![] };
    let Ok((_, text)) = capture(ps_file(&path, &[])) else { return vec![] };
    let (Some(s), Some(e)) = (text.find('['), text.rfind(']')) else {
        log(app, format!("Driver scan: {}", text.trim()));
        return vec![];
    };
    if e < s { return vec![]; }
    let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&text[s..=e]) else { return vec![] };
    let items: Vec<Item> = arr.iter().map(|v| {
        let class = v["driver_class"].as_str().unwrap_or("");
        let name = v["name"].as_str().unwrap_or("Driver");
        let id = v["id"].as_str().unwrap_or("");
        let blocked = v["blocked"].as_bool().unwrap_or(false) || is_blocked(id, name);
        Item {
            id: id.into(), name: name.into(), current: "installed".into(),
            available: v["version"].as_str().unwrap_or("").into(),
            source: "windows_driver".into(), category: driver_category(class).into(),
            status: if blocked { "blocked" } else { "outdated" }.into(), unknown: false,
            manufacturer: v["manufacturer"].as_str().unwrap_or("").into(),
        }
    }).collect();
    log(app, format!("Drivers: {} candidate(s)", items.len()));
    items
}

pub fn mock() -> Vec<Item> {
    let m = |id: &str, n: &str, c: &str, a: &str, s: &str, cat: &str, st: &str, unk: bool| Item {
        id: id.into(), name: n.into(), current: c.into(), available: a.into(), source: s.into(),
        category: cat.into(), status: st.into(), unknown: unk, manufacturer: String::new(),
    };
    vec![
        m("Git.Git", "Git", "2.44.0", "2.47.1", "winget", "Dev Tool", "outdated", false),
        m("Microsoft.VisualStudioCode", "Visual Studio Code", "1.93.1", "1.96.0", "winget", "Dev Tool", "outdated", false),
        m("Mozilla.Firefox", "Mozilla Firefox", "131.0", "133.0.3", "winget", "Application", "outdated", false),
        m("mock.fail", "Demo package (fails)", "1.0.0", "1.1.0", "winget", "Application", "outdated", false),
        m("VideoLAN.VLC", "VLC media player", "unknown", "3.0.21", "winget", "Application", "outdated", true),
        m("npm:typescript", "typescript", "5.4.5", "5.7.2", "npm", "Dev Tool", "outdated", false),
        m("pip:requests", "requests", "2.31.0", "2.32.3", "pip", "Dev Tool", "outdated", false),
        m("mock-wifi", "Intel(R) Wi-Fi 6E AX211 160MHz", "installed", "2024-10-02", "windows_driver", "Network Driver", "outdated", false),
        m("mock-bt", "Intel(R) Wireless Bluetooth(R)", "installed", "2024-09-18", "windows_driver", "Bluetooth Driver", "outdated", false),
        m("mock-audio", "Realtek(R) Audio", "installed", "2024-08-21", "windows_driver", "Audio Driver", "outdated", false),
        m("Nvidia.GeForceExperience", "NVIDIA GeForce Experience", "3.27", "3.28", "winget", "Application", "blocked", false),
        m("mock-gpu", "NVIDIA Display Driver", "installed", "2024-11-12", "windows_driver", "Display", "blocked", false),
    ]
}
