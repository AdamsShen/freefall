# Freefall Windows 客户端

This crate is the Tauri/WebView2 Windows client. It keeps session and safety
state in Rust workers and sends only bounded DTOs to the WebView.

## What it proves

- Tauri starts with a native tray icon and no main window.
- The existing Win32 layered overlay can live alongside Tauri's event loop.
- A Rust worker detects the hold-to-talk shortcut while the WebView is hidden.
  On an approved connected session it captures the current context frame,
  streams bounded PCM while held, ends the utterance with the real pointer,
  and releases the audio endpoints on release, disconnect, stop, or Live start.
- The WebView reaches Rust through Tauri IPC and cannot mark the screen as
  shared until an explicit approval command is received.
- The machine has a usable WebView2 runtime, and the bundle configuration asks
  Tauri's MSI bundler to install the Evergreen bootstrapper when it is missing.
- Live uses bounded WASAPI capture/render workers and playback generations.
- The native DirectComposition overlay renders rich cards and drawings without
  a full-screen WebView.
- Versioned history stores redacted tasks, clocks, confirmations and Dry-run
  replay data across restarts.
- Numbered teaching steps keep per-step visual annotations with previous/next
  navigation, and saved annotations can be restored across restarts without
  persisting answer cards, chat text, or password fields.

## Important COM rule

Do not call `freefall_windows::win::init()` on the Tauri main thread. It
initializes multithreaded COM, while Tao needs single-threaded apartment COM
for its window and drag/drop setup. Calling both on the same thread fails with
`RPC_E_CHANGED_MODE`.

COM initialization belongs on the background capture/session thread. The
overlay and hotkey worker do not require main-thread COM initialization.

## Run

From this directory:

```powershell
cargo test
cargo build
.\scripts\poc-smoke.ps1
```

Manual modes:

```powershell
cargo run -- --hidden-probe
cargo run -- --show
cargo run -- --self-test
```

With all three flags enabled, `--hidden-probe` creates the tray, overlay and
hotkey worker, proves no main window exists, then exits after three seconds.
With `rich_overlay` disabled it must log `overlay_disabled` and create no
overlay. `--show` exercises the same on-demand window path used by the tray
menu. `--self-test` runs the IPC checks and waits for a physical
Ctrl+Shift+Space press from the smoke script.

Diagnostics are written to `%TEMP%\freefall-tauri-poc.log` unless
`FREEFALL_POC_LOG` selects another path.

## Feature flags and release gates

Enable features independently at process start:

```powershell
$env:FREEFALL_FEATURES = 'live_duplex,rich_overlay,history_v2'
.\target\debug\freefall-windows-app.exe --show
```

The implementation plan and per-step checklist are in
`docs/implementation-plan-live-overlay-history.md`. Commands, hardware/provider
matrices, pass criteria and the sign-off table are in
`docs/release-verification-runbook.md`.

The production-binary capture gate writes the JPEG frames returned by the real
capture backend:

```powershell
$env:FREEFALL_FEATURES = 'rich_overlay'
.\target\debug\freefall-windows-app.exe --capture-gate
Remove-Item Env:FREEFALL_FEATURES
```

`scripts\performance-gate.ps1` measures real startup and idle WebView
resources. The diagnostics whitelist and its sentinel test are documented in
`docs/diagnostics-whitelist.md`.

## WebView2 installation path

`tauri.conf.json` uses `downloadBootstrapper` with silent installation. A
normal Tauri MSI build therefore embeds Microsoft's Evergreen bootstrapper and
installs WebView2 only when the runtime is absent.

The runtime detector checks the per-machine 32-bit, native per-machine, and
per-user EdgeUpdate client locations. The client refuses to claim success when
the version is empty or `0.0.0.0`.

This repository does not yet have the Tauri CLI in its normal build chain, so
the client also has a small WiX 5 packaging path that performs the same handoff:

```powershell
.\packaging\build-poc-msi.ps1
```

Pass `-Wix <path>` when `wix.exe` is not in the existing Windows packaging
cache. WiX 5 itself needs the .NET 8 runtime. The build writes
`target\poc-msi\Freefall.msi`, with product and install-directory names set to
Freefall.

The script downloads Microsoft's Evergreen bootstrapper, requires a valid
Microsoft Authenticode signature, embeds it in the MSI as a binary, and runs
`MicrosoftEdgeWebView2Setup.exe /silent /install` as a deferred custom action
after files are copied. The test machine already has WebView2, so the
bootstrapper is expected to be a fast no-op there.

The production replacement still needs one offline-enterprise decision:
continue with the small online Evergreen bootstrapper, or carry the much larger
Fixed Version Runtime in the installer.
