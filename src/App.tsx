import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getVersion } from "@tauri-apps/api/app";
import { Config, Env, HARD_EXCLUSIONS, Item, Report, Result, Status } from "./types";
import { GITHUB_URL, LINKEDIN_URL, RELEASES_API, SPONSOR_URL } from "./links";

const DEV_BUILD = import.meta.env.DEV; // dry-run toggle exists only in `tauri dev`, never in shipped builds
const DEFAULT_CFG: Config = { pinned: [], history: [], restore: true, dryRun: false, lastScan: "" };
const TABS = [["updates", "Updates"], ["dev", "Dev Packages"], ["pinned", "Pinned"], ["report", "Report"]] as const;
type Tab = (typeof TABS)[number][0];
const LABEL: Record<Status, string> = { outdated: "Outdated", blocked: "Excluded", queued: "Queued", updating: "Updating", updated: "Updated", failed: "Failed" };
const SRC: Record<string, string> = { winget: "WinGet", windows_driver: "Driver", npm: "npm", pip: "pip" };

const isDev = (i: Item) => i.source === "npm" || i.source === "pip" || i.category === "Dev Tool";
const nums = (v: string) => v.replace(/^[^\d]*/, "").split(/[.\-+]/).map(x => parseInt(x, 10)).map(n => (isNaN(n) ? 0 : n));
function bump(cur: string, lat: string): "" | "major" | "minor" | "patch" {
  if (!/\d/.test(cur) || !/\d/.test(lat)) return "";
  const a = nums(cur), b = nums(lat);
  if (a[0] !== b[0] || (a[0] === 0 && a[1] !== b[1])) return "major";
  return a[1] !== b[1] ? "minor" : "patch";
}
const newer = (a: string, b: string) => { const x = nums(a), y = nums(b); for (let i = 0; i < 3; i++) { if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) > (y[i] ?? 0); } return false; };

const Pin = ({ on }: { on: boolean }) => (
  <svg width="15" height="15" viewBox="0 0 24 24" fill={on ? "currentColor" : "none"} stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><path d="M12 17v5M9 3h6l-1 7 3 3H7l3-3z" /></svg>
);
const Heart = () => (<svg width="13" height="13" viewBox="0 0 24 24" fill="#db2777"><path d="M12 21s-7.5-4.6-9.6-9.1C1 8.7 2.7 5 6.2 5c2 0 3.2 1.1 3.8 2.2h0C10.6 6.1 11.8 5 13.8 5c3.5 0 5.2 3.7 3.8 6.9C15.5 16.4 12 21 12 21z" /></svg>);

function toMarkdown(r: Report) {
  const rows = r.rows.map(x => `| ${x.name} | ${x.source} | ${x.from} → ${x.to} | ${x.status} | ${x.error} |`).join("\n");
  return `# Pulse execution report\n\n- Time: ${r.at}\n- Duration: ${r.secs}s${r.dryRun ? " (dry run)" : ""}\n- Updated: ${r.updated}\n- Failed: ${r.failed}\n- Reboot recommended: ${r.reboot ? "yes" : "no"}\n\n| Item | Source | Version | Status | Error |\n|---|---|---|---|---|\n${rows}\n`;
}
const Tag = ({ it }: { it: Item }) => { const b = isDev(it) ? bump(it.current, it.available) : ""; return b ? <span className={"tag " + b}>{b}</span> : null; };

export default function App() {
  const [cfg, setCfg] = useState<Config>(DEFAULT_CFG);
  const [env, setEnv] = useState<Env | null>(null);
  const [items, setItems] = useState<Item[]>([]);
  const [res, setRes] = useState<Record<string, Result>>({});
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [tab, setTab] = useState<Tab>("updates");
  const [q, setQ] = useState("");
  const [logs, setLogs] = useState<string[]>([]);
  const [open, setOpen] = useState(false);
  const [scanning, setScanning] = useState(false);
  const [running, setRunning] = useState(false);
  const [prog, setProg] = useState({ label: "", pct: 0 });
  const [scanned, setScanned] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [ack, setAck] = useState(false);
  const [ver, setVer] = useState("");
  const [upd, setUpd] = useState<{ v: string; url: string } | null>(null);
  const [toast, setToast] = useState<{ msg: string; path?: string } | null>(null);
  const logEnd = useRef<HTMLDivElement>(null);

  const cfgR = useRef(cfg); cfgR.current = cfg;
  const resR = useRef(res); resR.current = res;
  const batchR = useRef<Item[]>([]);
  const dry = DEV_BUILD && cfg.dryRun;

  const persist = (next: Config) => { setCfg(next); invoke("save_config", { value: next }).catch(() => {}); };
  const pinned = useMemo(() => new Set(cfg.pinned), [cfg.pinned]);
  const eff = (it: Item): Status => res[it.id]?.status ?? it.status;
  const selectable = (it: Item) => !pinned.has(it.id) && ["outdated", "failed"].includes(eff(it));
  const open_ = (url: string) => invoke("open_url", { url }).catch(() => {});

  useEffect(() => {
    invoke<Partial<Config>>("load_config").then(c => setCfg({ ...DEFAULT_CFG, ...c })).catch(() => {});
    const poll = () => invoke<Env>("check_environment").then(setEnv).catch(() => {});
    poll();
    const t = setInterval(poll, 10000);
    (async () => {
      try {
        const cur = await getVersion(); setVer(cur);
        const r = await fetch(RELEASES_API);
        if (!r.ok) return;
        const j = await r.json();
        const latest = String(j.tag_name || "").replace(/^v/, "");
        if (latest && newer(latest, cur)) setUpd({ v: latest, url: String(j.html_url) });
      } catch { /* offline or no release yet: stay quiet */ }
    })();
    return () => clearInterval(t);
  }, []);

  useEffect(() => {
    let off: (() => void)[] = []; let dead = false;
    (async () => {
      const fns = await Promise.all([
        listen<string>("log-line", e => setLogs(l => [...l.slice(-499), e.payload])),
        listen<{ label: string; pct: number }>("scan-progress", e => setProg(e.payload)),
        listen<{ id: string; status: Status; error?: string | null; reboot?: boolean }>("item-status", e => {
          const { id, status, error, reboot } = e.payload;
          resR.current = { ...resR.current, [id]: { status, error, reboot } };
          setRes(r => ({ ...r, [id]: { status, error, reboot } }));
        }),
        listen<{ reboot: boolean; secs: number }>("batch-complete", e => {
          const rows = batchR.current.map(it => {
            const r = resR.current[it.id];
            return { name: it.name, source: SRC[it.source], from: it.current, to: it.available, status: r?.status ?? "skipped", error: r?.error ?? "" };
          });
          const rep: Report = {
            at: new Date().toLocaleString(), secs: e.payload.secs, reboot: e.payload.reboot, dryRun: DEV_BUILD && cfgR.current.dryRun,
            updated: rows.filter(x => x.status === "updated").length, failed: rows.filter(x => x.status === "failed").length, rows,
          };
          const c = cfgR.current;
          persist({ ...c, history: [rep, ...c.history].slice(0, 20) });
          setRunning(false); setSel(new Set()); setTab("report");
        }),
      ]);
      if (dead) fns.forEach(f => f()); else off = fns;
    })();
    return () => { dead = true; off.forEach(f => f()); };
  }, []);

  useEffect(() => { logEnd.current?.scrollIntoView(); }, [logs, open]);
  useEffect(() => {
    if (!confirm) return;
    const k = (e: KeyboardEvent) => e.key === "Escape" && setConfirm(false);
    window.addEventListener("keydown", k); return () => window.removeEventListener("keydown", k);
  }, [confirm]);

  const online = dry || !!env?.online;
  const scan = async () => {
    setScanning(true); setOpen(true); setProg({ label: "Starting…", pct: 2 }); setRes({}); setItems([]); setSel(new Set());
    try {
      const list = await invoke<Item[]>("scan_system", { dryRun: dry });
      setItems(list); setScanned(true);
      // Dev packages are never pre-selected: updating them can break project environments.
      setSel(new Set(list.filter(i => i.status === "outdated" && !i.unknown && !pinned.has(i.id) && !isDev(i)).map(i => i.id)));
      persist({ ...cfgR.current, lastScan: new Date().toLocaleString() });
      setTab("updates");
    } catch (e) { setLogs(l => [...l, `Scan failed: ${e}`]); }
    setScanning(false);
  };

  const chosen = items.filter(i => sel.has(i.id) && selectable(i));
  const nDev = chosen.filter(isDev).length;
  const nDrv = chosen.filter(i => i.source === "windows_driver").length;
  const nApp = chosen.length - nDev - nDrv;
  const run = async () => {
    setConfirm(false);
    batchR.current = chosen;
    setRes(r => { const n = { ...r }; chosen.forEach(i => (n[i.id] = { status: "queued" })); return n; });
    setRunning(true); setOpen(true);
    try { await invoke("start_updates", { items: chosen, restore: cfg.restore, dryRun: dry }); }
    catch (e) { setLogs(l => [...l, `Update failed to start: ${e}`]); setRunning(false); }
  };

  const visible = items.filter(i => {
    const p = pinned.has(i.id);
    if (tab === "pinned" ? !p : p) return false;
    if (tab === "updates" && isDev(i)) return false;
    if (tab === "dev" && !isDev(i)) return false;
    return !q || (i.name + i.id).toLowerCase().includes(q.toLowerCase());
  });
  const selectableVisible = visible.filter(selectable);
  const allOn = selectableVisible.length > 0 && selectableVisible.every(i => sel.has(i.id));
  const toggle = (id: string) => setSel(s => { const n = new Set(s); n.has(id) ? n.delete(id) : n.add(id); return n; });
  const togglePin = (id: string) => { persist({ ...cfg, pinned: pinned.has(id) ? cfg.pinned.filter(x => x !== id) : [...cfg.pinned, id] }); setSel(s => { const n = new Set(s); n.delete(id); return n; }); };

  const live = items.filter(i => i.status === "outdated" && !pinned.has(i.id) && eff(i) !== "updated");
  const cntUpdates = live.filter(i => !isDev(i)).length;
  const cntDev = live.filter(isDev).length;
  const excluded = items.filter(i => i.status === "blocked").length;
  const report = cfg.history[0];
  const exportReport = async (ext: "md" | "json") => {
    if (!report) return;
    try {
      const path = await invoke<string>("export_report", { contents: ext === "md" ? toMarkdown(report) : JSON.stringify(report, null, 2), ext });
      setToast({ msg: "Report saved", path }); setTimeout(() => setToast(null), 8000);
    } catch (e) { setToast({ msg: `Export failed: ${e}` }); }
  };
  const counts: Record<string, number> = { updates: cntUpdates, dev: cntDev, pinned: cfg.pinned.length };

  return (
    <div className="app">
      <header>
        <div className="brand"><div className="logo"><svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="#fff" strokeWidth="3" strokeLinecap="round" strokeLinejoin="round"><path d="M2 12h5l3-8 4 16 3-8h5" /></svg></div>Pulse</div>
        <div className="net"><span className={"dot" + (env?.online ? "" : " off")} />{env === null ? "Checking…" : env.online ? (env.ssid || "Online") : "Offline"}</div>
        <div className="sp" />
        <button className="btn ghost" disabled={scanning || running || !online} onClick={scan}>{scanning ? "Scanning…" : "Scan System"}</button>
        <button className="btn" disabled={scanning || running || !online || chosen.length === 0} onClick={() => { setAck(false); setConfirm(true); }}>{running ? "Updating…" : `Update Selected (${chosen.length})`}</button>
      </header>
      {upd && <div className="banner info">Pulse v{upd.v} is available. <button className="link" style={{ color: "#1d4ed8", textDecoration: "underline" }} onClick={() => open_(upd.url)}>Download the new installer</button> (it upgrades your current install in place).</div>}
      {env && !env.admin && !dry && <div className="banner warn">Pulse is not running as Administrator. Silent installs and driver updates may fail. Relaunch as admin.</div>}
      {env && !env.online && !dry && <div className="banner bad">No internet connection. Scanning and updating are disabled.</div>}
      {report?.reboot && tab === "report" && <div className="banner info">Restart recommended to finalize Wi-Fi/Chipset driver updates.</div>}
      {scanning && <div className="scanwrap" title={prog.label}><i style={{ width: prog.pct + "%" }} /></div>}

      <div className="metrics">
        {([["Scanned", items.length], ["Updates available", live.length], ["Selected", chosen.length], ["Excluded by safety guard", excluded]] as const).map(([l, n]) => (
          <div className="card" key={l}><div className="l">{l}</div><div className="n">{n}</div></div>
        ))}
      </div>
      <div className="bar">
        <div className="tabs">{TABS.map(([k, l]) => <button key={k} className={"tab" + (tab === k ? " on" : "")} onClick={() => setTab(k)}>{l}{counts[k] > 0 && <span className="count">{counts[k]}</span>}</button>)}</div>
        <div className="sp" />
        {tab !== "report" && <input className="search" placeholder="Search" value={q} onChange={e => setQ(e.target.value)} />}
      </div>
      {scanning && <div className="muted" style={{ padding: "0 20px 6px" }}>{prog.label}</div>}

      <div className="main">
        {tab === "updates" && cntDev > 0 && (
          <div className="note amber"><span>{cntDev} dev package{cntDev > 1 ? "s" : ""} have updates. They are kept separate and never selected automatically, so your project environments stay intact.</span><div className="sp" /><button className="btn ghost sm" onClick={() => setTab("dev")}>Review</button></div>
        )}
        {tab === "dev" && (
          <div className="note amber"><span><b>Careful:</b> global npm/pip packages and dev tools may be pinned to older versions by your projects. Nothing here is selected for you. Check the version jump (major changes are flagged) and pin anything you don't want touched.</span></div>
        )}
        {tab === "report" ? (
          !report ? <div className="empty">No updates have been run yet.</div> : (
            <div className="rep">
              <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
                <div className="muted">{report.at} · {report.secs}s{report.dryRun ? " · dry run" : ""} · <b style={{ color: "#065f46" }}>{report.updated} updated</b> · <b style={{ color: "#991b1b" }}>{report.failed} failed</b> · reboot {report.reboot ? "recommended" : "not needed"}</div>
                <div className="sp" />
                <button className="btn ghost" onClick={() => exportReport("md")}>Export .md</button>
                <button className="btn ghost" onClick={() => exportReport("json")}>Export .json</button>
              </div>
              <table style={{ marginTop: 10 }}>
                <thead><tr><th>Item</th><th>Version</th><th>Status</th><th>Details</th></tr></thead>
                <tbody>{report.rows.map((r, i) => (
                  <tr key={i}><td>{r.name}<span className="src">{r.source}</span></td>
                    <td className="mono">{r.from}<span className="arrow">→</span>{r.to}</td>
                    <td><span className={"pill p-" + r.status}>{LABEL[r.status as Status] ?? r.status}</span></td>
                    <td className="muted">{r.error}</td></tr>))}</tbody>
              </table>
              {cfg.history.length > 1 && <>
                <h3>Previous runs</h3>
                {cfg.history.slice(1).map((h, i) => <div key={i} className="muted" style={{ padding: "3px 0" }}>{h.at} · {h.updated} updated · {h.failed} failed</div>)}
              </>}
            </div>)
        ) : visible.length === 0 ? (
          <div className="empty">{scanning ? "Scanning…" : tab === "pinned" ? "Nothing pinned. Use the pin icon to skip an item." : scanned ? "Everything here is up to date." : "Click Scan System to look for updates."}</div>
        ) : (
          <table>
            <thead><tr>
              <th style={{ width: 30 }}><input type="checkbox" checked={allOn} disabled={running} onChange={() => setSel(s => { const n = new Set(s); selectableVisible.forEach(i => allOn ? n.delete(i.id) : n.add(i.id)); return n; })} /></th>
              <th>Name</th><th>Category</th><th>Installed → Latest</th><th>Status</th><th style={{ width: 40 }} />
            </tr></thead>
            <tbody>{visible.map(it => {
              const st = eff(it); const can = selectable(it);
              return (
                <tr key={it.id} className={st === "blocked" ? "dim" : ""}>
                  <td><input type="checkbox" disabled={!can || running} checked={sel.has(it.id) && can} onChange={() => toggle(it.id)} /></td>
                  <td>{it.name}<span className="src">{SRC[it.source]}</span>{it.unknown && <span className="src" title="Installed version unknown. Upgrading may reinstall.">unknown ver</span>}</td>
                  <td className="muted">{it.category}</td>
                  <td className="mono">{it.current}<span className="arrow">→</span>{it.available}<Tag it={it} /></td>
                  <td><span className={"pill p-" + st} title={res[it.id]?.error ?? ""}>{LABEL[st]}</span>{st === "updating" && <div className="prog"><i /></div>}</td>
                  <td><button className={"icon" + (pinned.has(it.id) ? " on" : "")} title={pinned.has(it.id) ? "Unpin" : "Pin / ignore"} onClick={() => togglePin(it.id)}><Pin on={pinned.has(it.id)} /></button></td>
                </tr>);
            })}</tbody>
          </table>
        )}
      </div>

      <div className="drawer">
        <div className="dhead" onClick={() => setOpen(o => !o)}>{open ? "▾" : "▸"} Activity log <span className="mono">({logs.length})</span></div>
        {open && <div className="log">{logs.map((l, i) => <div key={i}>{l}</div>)}<div ref={logEnd} /></div>}
      </div>
      <div className="foot">
        <span title={"Never touched: " + HARD_EXCLUSIONS.join(", ")}>Safety guard on</span>
        {DEV_BUILD && <label style={{ display: "flex", gap: 5, alignItems: "center" }}><input type="checkbox" checked={cfg.dryRun} onChange={e => persist({ ...cfg, dryRun: e.target.checked })} />dry-run (dev only)</label>}
        {cfg.lastScan && <span>Last scan: {cfg.lastScan}</span>}
        <div className="sp" />
        <span>Pulse {ver && "v" + ver} · Developed by <b style={{ color: "#111827", fontWeight: 600 }}>Aashir Zayd</b></span>
        {LINKEDIN_URL && <button className="link" onClick={() => open_(LINKEDIN_URL)}>LinkedIn</button>}
        <button className="link" onClick={() => open_(GITHUB_URL)}>GitHub</button>
        <button className="spons" onClick={() => open_(SPONSOR_URL)}><Heart />Sponsor</button>
      </div>

      {confirm && (
        <div className="overlay" onClick={() => setConfirm(false)}>
          <div className="modal" onClick={e => e.stopPropagation()}>
            <h2>Update {chosen.length} item{chosen.length > 1 ? "s" : ""}?</h2>
            <div className="muted">Updates run one at a time, silently in the background.</div>
            <div className="sum">
              <div><b>{nApp}</b><span>Apps</span></div><div><b>{nDrv}</b><span>Drivers</span></div><div><b>{nDev}</b><span>Dev packages</span></div>
            </div>
            {nDev > 0 && (
              <div className="warnbox">
                <b>Dev packages selected</b>
                <p>These can break projects that depend on older versions.</p>
                <ul>{chosen.filter(isDev).slice(0, 8).map(i => <li key={i.id}>{i.name} <span className="mono">{i.current} → {i.available}</span><Tag it={i} /></li>)}{nDev > 8 && <li>and {nDev - 8} more</li>}</ul>
                <label className="chk" style={{ margin: 0 }}><input type="checkbox" checked={ack} onChange={e => setAck(e.target.checked)} />I understand and want to update these</label>
              </div>
            )}
            <label className="chk"><input type="checkbox" checked={cfg.restore} onChange={e => persist({ ...cfg, restore: e.target.checked })} />Create a system restore point first (recommended)</label>
            <div className="actions">
              <button className="btn ghost" onClick={() => setConfirm(false)}>Cancel</button>
              <button className="btn" disabled={nDev > 0 && !ack} onClick={run}>Update now</button>
            </div>
          </div>
        </div>
      )}
      {toast && <div className="toast">{toast.msg}{toast.path && <button onClick={() => invoke("reveal_file", { path: toast.path })}>Show in folder</button>}</div>}
    </div>
  );
}
