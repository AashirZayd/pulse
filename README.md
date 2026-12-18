# Pulse

Lightweight Windows updater for apps, dev tools (WinGet, npm, pip) and non-GPU hardware drivers.
Never touches Windows OS updates or NVIDIA / AMD / Intel graphics drivers.

## Get the installer (no local toolchain needed)
1. Create a GitHub repo, push this folder to `main`.
2. Open the repo's **Actions** tab and run **Build Pulse installer** (it also runs on every push).
3. When it finishes (about 8-12 min the first time), download the **Pulse-Setup** artifact. It contains `Pulse_1.0.0_x64-setup.exe`.
4. Tag `v1.0.0` and the installer is also attached to a GitHub Release.

## Build locally (Windows)
Install Node 20+, Rust (rustup) and WebView2 (already on Windows 10/11), then:
```
npm install
npm run tauri build
```
Installer output: `src-tauri/target/release/bundle/nsis/`

## Dev
Run `npm run tauri dev` from an **elevated** terminal. The admin manifest is only embedded in release builds.
Turn on **Dry-run** in settings (gear icon) to test the whole flow without changing anything.
