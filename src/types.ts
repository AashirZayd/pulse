export type Source = "winget" | "windows_driver" | "npm" | "pip";
export type Status = "outdated" | "blocked" | "queued" | "updating" | "updated" | "failed";

export interface Item {
  id: string; name: string; current: string; available: string;
  source: Source; category: string; status: "outdated" | "blocked";
  unknown: boolean; manufacturer: string;
}
export interface Result { status: Status; error?: string | null; reboot?: boolean }
export interface Env { online: boolean; ssid: string; admin: boolean }
export interface ReportRow { name: string; source: string; from: string; to: string; status: string; error: string }
export interface Report {
  at: string; secs: number; updated: number; failed: number; reboot: boolean; dryRun: boolean; rows: ReportRow[];
}
export interface Config { pinned: string[]; history: Report[]; restore: boolean; dryRun: boolean; lastScan: string }
export const HARD_EXCLUSIONS = ["NVIDIA", "GeForce", "CUDA", "Display", "Graphics", "Radeon", "Windows OS updates"];
