# Mac ↔ Windows Freefall Parity Gap Matrix

Audit date: 2026-12-27 (Asia/Shanghai)  
Scope: Mac implementation under `app/Sources/FreefallCore` and
`app/Sources/FreefallApp`; Windows implementation under
`clients/windows-app` (Rust/Tauri app, UI, packaging, and shared client crates).

This matrix was refreshed from the current working tree, automated tests, and
recorded Windows acceptance reports. It does not treat source inspection as a
real-window or hardware test. Checked boxes mean code/test evidence exists;
unchecked boxes are still required work or acceptance gates.

## Executive conclusion

Windows is a runnable, installable test build with substantial Mac parity, but
it is **not yet at full parity or final release acceptance**.

Implemented and covered by automated tests:

- First-run onboarding layer, persistent resume, recipient-based disclosure,
  re-consent after provider changes, and rerun-onboarding entry.
- Planner provider/model UI and independent Credential Manager slots; optional
  Magpie detection; three independent Live provider keys; app-owned brain
  auto-start, reuse, port fallback, secret isolation, and exit cleanup.
- Work modes with Live as an orthogonal overlay, Home current-task/answer/Stop
  surfaces, configurable talk/stop/open shortcuts, microphone selection,
  SAPI/OpenAI reply speech, history, teaching steps, saved annotations,
  safety settings, memory/app notes, and redacted diagnostic copy.
- An MSI that bundles an isolated embedded-Python brain runtime instead of
  depending on the repository `.venv`.

Recorded real-environment progress:

- Real Gemini Live exercised real Windows microphone input, audible output,
  screen frames in a pure Live session, changed screen content within the same
  session, Stop/release, and app-owned brain cleanup. See
  `.scratch/gemini-live-e2e/REPORT.md` and
  `.scratch/gemini-live-video-reverify/REPORT.md`.
- Clean barge-in is **not verified**: speaker output was captured by the real
  microphone and polluted the interruption test.
- OpenAI Realtime, Qwen Omni, Drive + Live, clean-machine MSI install, mixed-DPI
  capture, device hot-plug, and signed update/rollback are not fully verified.

Remaining product gaps are concentrated in:

1. Planner administration: ChatGPT-plan trust/sign-in on Windows and runtime
   provider-error recovery acceptance in a real window (the structured state
   and recovery actions are implemented and unit/static tested).
2. Speech input acceptance: real microphone push-to-talk, real cloud STT
   provider calls, device changes, and final MSI lifecycle verification.
3. Privacy/capability acceptance: real capture-policy failures plus forced
   missing-device, elevation, capture, and mask recovery paths.
4. Lifecycle administration: signed update check/install and rollback.
5. Full real-device acceptance, including clean interruption, Drive + Live,
   multi-monitor mixed scale, OpenAI/Qwen Live, and clean-machine install.

## Status legend

| Mark | Meaning |
|---|---|
| ✅ | Implemented in code and supported by automated/static tests; any real-device items remain open. |
| ◐ | Implemented in part, wired but awaiting real acceptance, or missing a material sub-capability. |
| ✗ | Missing in the Windows product or not wired to the actual app. |
| ↪ | Windows-specific adaptation or addition; preserve rather than remove for layout parity. |

P0 = release/usability blocker or core safety item. P1 = important Mac parity
behavior. P2 = secondary administration/convenience parity.

Windows parity work stays inside the existing Windows shell: **Home**, **Reply
Voice**, **Screen Teaching**, **Task History**, **Model Service**, and **System
Status**. Do not recreate the Mac Popover/Settings layout and do not restore a
separate top-level Live page.

## P0 release gates

- [ ] Install the MSI as a fresh Windows user with no repository checkout, no
      `.venv`, no system Python, and no manually started brain; launch, connect,
      run a dry-run task, and verify app-owned brain cleanup on exit.
- [ ] Complete first-run onboarding in a real fresh profile, close/reopen at a
      middle step, confirm disclosure and capability gates cannot be skipped,
      and finish back into the normal sidebar shell.
- [ ] Configure a real planning model without environment variables and run a
      first task. Missing key/model states must offer a recovery action rather
      than only an error toast.
- [ ] Change planner or Live vendor company; confirm the new recipient set is
      shown and accepted before any new frame/audio/task content is sent.
- [ ] Stop task, Live, pending confirmation, and speech from Home and a
      configured global stop shortcut. Release-window background tests now
      cover Esc Esc and configured talk/open/stop, but the rebuilt MSI-installed
      executable still needs the same acceptance pass.
- [ ] Complete clean real-device acceptance for at least one Live provider:
      microphone + changing screen video + audible reply + clean manual
      barge-in + Stop/release. Gemini audio/video/Stop have evidence, but clean
      barge-in remains open.
- [ ] Launch the installed build with `FREEFALL_*` cleared and verify all six
      current navigation pages remain visible and functional.

## A. Onboarding, disclosure, and model readiness

### A1. First-run onboarding flow, steps, gates, and resume

- **Status / priority:** ◐ Implemented and automated; real-window acceptance
  open — **P0**
- **Mac baseline:** onboarding has agent, share, permissions, voice, and
  practice stages; share/permissions are non-skippable; progress resumes.
- **Windows current state:** `src/onboarding.rs`, onboarding commands in
  `src/main.rs`, and the modal in `ui/index.html` implement five steps:
  welcome, share, permissions, voice, practice. Progress is versioned and
  persisted. The UI gates Next/Finish on disclosure coverage and capabilities,
  supports close/resume, and System Status exposes **Run onboarding again**.
  The practice step is guidance only; it is not a Demo first-look task or an
  agent/model configuration step.
- **Acceptance checklist:**
  - [x] Progress, completion, reset, and restart recovery are unit-tested.
  - [x] Static/UI tests assert the disclosure and capability gates and rerun
        entry are wired.
  - [ ] Fresh-profile launch opens onboarding in the real installed window.
  - [ ] Closing midway and reopening resumes the visible step.
  - [ ] Completing or rerunning returns to the normal six-page sidebar.
  - [ ] Onboarding includes a real first-look/practice path once A3 exists.

### A2. Recipient-based disclosure and re-consent on provider change

- **Status / priority:** ✅ Implemented with automated/static coverage; real
  frame-gating acceptance open — **P0**
- **Mac baseline:** consent covers the exact current recipient set, including
  planner vendor, active Live, speech destination, memory, and notes; provider
  changes require fresh disclosure.
- **Windows current state:** `src/consent_store.rs` uses version 2 and stores
  the accepted recipient set. Legacy boolean/malformed files fail closed.
  `current_disclosure_recipients` derives planner vendor (including an
  OpenRouter upstream vendor), active Live vendor, and OpenAI speech when
  enabled. Local memory/app notes flow only to the currently disclosed planner,
  so they do not add another vendor. Home and onboarding render the recipients
  and changed/pending/approved state. Model, Live, and speech changes refresh
  disclosure; uncovered consent blocks session/Live. Saving a planner model in
  the UI now applies the pushed disclosure snapshot, so the recipient list
  updates in place instead of showing the previous provider until restart.
- **Acceptance checklist:**
  - [x] Unit tests cover exact-set coverage, removal behavior, clear, malformed
        files, and legacy re-consent.
  - [x] Static tests assert provider changes, Home recipient rendering, and
        Live-start disclosure checks.
  - [x] In a real isolated window, saving a planner change between local Ollama
        and OpenRouter refreshed the Home recipient list immediately and
        required fresh consent for the new recipient set without a restart.
  - [ ] In the installed app, switch planner and Live company and verify no
        frame/audio/task data leaves before approval.
  - [ ] Verify memory/app-note text is never sent when their switches disable
        it and that its recipient remains the disclosed planner.

### A3. First-look Demo, Ollama discovery, availability recovery, ChatGPT plan

- **Status / priority:** ◐ Demo, Ollama discovery, recovery, and key checks
  implemented; ChatGPT plan open — **P1**, recovery P0 with no model — **P0**
- **Mac baseline:** supports immediate local Demo, manual providers, detected
  local models/signed-in CLIs, ChatGPT-plan guidance, key verification, and
  actionable missing/unavailable model states.
- **Windows current state:** Model Service offers OpenRouter, OpenAI, Anthropic,
  Gemini, DeepSeek, Local/Ollama, and an explicitly offline Demo. The Demo is
  selectable without a key; runtime tests and the real window show that it is
  limited to Guide or dry-run and cannot start Live. `model_readiness.rs`
  discovers installed Ollama models only at the two fixed loopback addresses,
  recommends explicit vision models, and drives a localized missing-key,
  missing-model, unavailable-local-engine, and vision-capable recovery card.
  A real window showed the unavailable-Ollama guidance without persisting a
  changed model. Cloud-key save now first performs the Mac-aligned free models
  or key request with WinHTTP: refusal does not save, limited and unavailable
  results save with the corresponding warning, and no key value is logged.
  A real window verified an invalid OpenRouter key was refused and not stored.
  ChatGPT-plan CLI discovery, trusted Windows execution, and sign-in guidance
  are still not implemented; Start Ollama and Pull Vision currently tell the
  user what to do and recheck rather than launching/installing it themselves.
- **Acceptance checklist:**
  - [x] Offline Demo is selectable without keys and cannot leave dry-run/Guide
        or start Live; runtime and real-window evidence exist.
  - [ ] A clean user completes a visible first Demo task through onboarding and
        the normal Home answer path before saving any key.
  - [x] Ollama discovery is fixed to loopback, model names are bounded, and
        vision-model selection and persistence are wired and tested.
  - [x] Missing key/model and unavailable Ollama states expose localized
        readiness text and one direct configure, select, or recheck action.
  - [x] Cloud key verification distinguishes valid, limited, refused, and
        unreachable; a real refusal leaves the stored state unchanged.
  - [ ] Any ChatGPT-plan path uses an existing trusted CLI/session boundary and
        never reads or logs account tokens itself.

### A4. Permission and capability checks with recovery guidance

- **Status / priority:** ◐ Consolidated checks and recovery wired; real
  unavailable-device scenarios open — **P1**
- **Mac baseline:** onboarding/settings checks screen, microphone, input, and
  other required permissions with recovery guidance.
- **Windows current state:** onboarding checks tray, WebView2, native overlay,
  and registered shortcuts, with a no-restart recheck. `capability_readiness.rs`
  now adds five bounded live checks to both onboarding and System Status:
  Windows Graphics Capture support and monitor count, active WASAPI
  input/output endpoints and defaults, saved-microphone fallback, interactive
  desktop/elevation readiness, and password-mask health. Checks do not capture
  pixels or open audio streams and expose only static reason codes plus a
  display count. Non-ready rows provide Recheck, Open microphone settings, or
  Open Windows sound settings. Drive connection now refuses capture or input
  when either preflight is not ready, after the existing separate consent gate.
- **Acceptance checklist:**
  - [x] Tray/WebView2/overlay/shortcut readiness feeds the onboarding gate.
  - [x] Recheck is wired without restarting the app.
  - [x] Every checked Windows capability has Ready / Needs attention /
        Unavailable state and a concrete recovery action. Unit/static tests
        cover every state; the real ready path passed in System Status and
        onboarding.
  - [x] Drive cannot connect when required capture/input capability is
        unavailable, and the existing check still refuses Drive when separate
        consent is absent. The invariant is unit-tested and wired into
        `connect_session`; a real forced-failure connection attempt remains in
        the next item.
  - [ ] Force missing speaker, disconnected saved microphone, elevated
        foreground, unsupported capture, and mask failure, then operate each
        recovery action on real Windows hardware.
  - [ ] Surface a capture failure that occurs after a session starts through
        the same recovery card without losing safe mode or Live state.

## B. Planner models, Live providers, keys, and brain lifecycle

### B1. Ordinary planner provider/model/key configuration

- **Status / priority:** ◐ Core implemented/automated and real-window key
  refusal verified; all-provider acceptance open — **P0**
- **Mac baseline:** planner provider/model and per-provider credentials are
  separate from voice/Live keys; only the selected key is passed to the owned
  brain.
- **Windows current state:** `src/model_settings.rs`,
  `src/model_credentials.rs`, Model Service UI, and Tauri commands expose seven
  providers, including offline Demo, with default/editable model names.
  Password inputs are cleared
  after save; the UI reports only configured/missing. Credentials use dedicated
  Credential Manager targets. `brain_runtime_environment` passes only the
  selected planner key/spec plus required Live keys to an app-owned brain.
  Changes restart/reconnect an owned brain when permitted and leave an external
  brain untouched. Windows missing-key text points to Model Service when an
  app-owned brain was started. Status DTOs now serialize the camel-case field
  names the UI consumes; previously every save-key button was disabled in the
  real window even though the backend command worked.
- **Acceptance checklist:**
  - [x] Provider/model selection and credentials persist; static tests verify
        password fields and no browser-storage secret copy.
  - [x] Only selected planner and required Live keys enter the owned-brain
        environment; owner tokens and env values are redacted from logs.
  - [ ] Verify all six providers with real validation, including distinct
        invalid-key/unreachable/unsupported-model responses.
  - [x] Key pre-save verification, refusal-without-save, and loopback Ollama
        discovery are wired and covered by Rust/UI tests plus a real refusal.
  - [ ] Real-window test that changing planner resumes the current safe
        mode/Live state without duplicating work.

### B2. Optional Magpie gateway

- **Status / priority:** ✅ Implemented, Windows extension, optional — **P2**
- **Mac baseline:** no default Magpie dependency.
- **Windows current state:** `src/model_service.rs` accepts only loopback
  gateway URLs, reads `/v1/models`, preserves existing config on detection
  failure, and writes the OpenAI-compatible provider only after explicit apply.
  Magpie is not bundled or installed. Its Model Service card remains optional
  alongside native providers.
- **Acceptance checklist:**
  - [x] Loopback boundary, model parsing, atomic config replacement, and
        failure-preserves-config behavior are tested.
  - [x] No Magpie executable/process is part of Freefall packaging.
  - [ ] Verify detect/apply/restart behavior in a real window both with Magpie
        absent and present.

### B3. Brain auto-start, reuse, port fallback, and exit cleanup

- **Status / priority:** ✅ Implemented and integration-tested; installed
  real-window acceptance open — **P1**
- **Mac baseline:** app starts a local brain when configured, handles external
  reuse/owned cleanup, and exposes an automatic-start switch.
- **Windows current state:** `src/brain_service.rs` selects bundled then repo
  Python, launches hidden with an ownership token, reuses a matching owned
  instance, treats an existing service as external, supports port fallback, and
  terminates only the owned process on exit. `src/brain_settings.rs` persists
  default-on auto-start. Startup waits for consent before connecting but can
  prepare an owned brain as documented; external brains never receive saved
  planner/Live keys.
- **Acceptance checklist:**
  - [x] Unit/integration tests cover local-address eligibility, bundled
        discovery, reuse, restart, port fallback, environment scrubbing,
        redacted logging, and cleanup ownership.
  - [ ] Installed build auto-starts and connects after consent.
  - [ ] Disabling the switch never launches an app-owned brain.
  - [ ] External brain survives app exit; owned brain and listeners are gone.

### B4. Clean-machine packaged brain/runtime and MSI

- **Status / priority:** ◐ Packaging implemented and layout-tested; clean
  machine/release acceptance open — **P0**
- **Mac baseline:** distributed app carries its runtime and exposes explicit
  install/start errors.
- **Windows current state:** `packaging/stage-brain-runtime.ps1` stages embedded
  Python 3.13.17 and 36 hash-locked dependencies; exact Authenticode signer
  checks are applied to shipped Python binaries. The WiX MSI installs
  `bin/freefall-windows-app.exe` and `brain/python/python.exe` under
  `%LOCALAPPDATA%\Freefall`, matching `brain_service.rs`. An isolation test
  copies staging to a path with spaces, poisons Python environment variables,
  and verifies offline imports and `serve --help`. `pytest
  tests/test_windows_app_msi_brain.py` covers nine packaging invariants, and a
  local MSI was built with 2,544 files.
- **Acceptance checklist:**
  - [x] Bundled runtime/dependencies are pinned/hashed and do not require `.venv`,
        PATH Python, or repository imports.
  - [x] MSI file table contains client and bundled brain layout.
  - [x] Offline staging/import/layout tests pass.
  - [ ] Fresh Windows user/VM installs and launches without repo/system Python.
  - [ ] WebView2-missing clean-machine bootstrap/first launch succeeds.
  - [ ] Upgrade from a prior version, in-use upgrade/uninstall, and no orphan
        brain process are verified.
  - [ ] Code signing, Smart App Control/antivirus, ICE38/64/91 disposition, and
        first-launch timing are recorded.

### B5. Live provider selection and three independent credentials

- **Status / priority:** ✅ Implemented and automated; two providers lack real
  acceptance — **P1**
- **Mac baseline:** Live provider and provider credentials are independent from
  planner credentials; enabling Live adds the active recipient company.
- **Windows current state:** `src/live_settings.rs`,
  `src/live_credentials.rs`, Model Service, and runtime wiring support Gemini
  Live, OpenAI Realtime, and Qwen Omni with separate credentials and one active
  provider. All keys may remain saved while switching the active provider only
  affects subsequent Live sessions. A2 disclosure adds the selected Live
  vendor. Real Gemini Live used this path successfully.
- **Acceptance checklist:**
  - [x] Three empty password fields, independent save/clear/configured state,
        single-provider selection, and no browser-secret storage are tested.
  - [x] Only the selected Live provider is sent to the brain.
  - [ ] Real OpenAI Realtime and Qwen Omni sessions pass.
  - [ ] Real-window provider switching restarts/stops Live only when required
        and preserves other saved keys.

### B6. Structured provider health, errors, and recovery

- **Status / priority:** ◐ Implemented/automated; real-window network and
  missing-key paths verified, real cloud 401/429/model-404 paths open — **P1**
- **Mac baseline:** missing/unavailable model and provider states are visible
  before use and offer a direct recovery action.
- **Windows current state:** UI has Live/speech/model error surfaces and basic
  configured/missing status. Brain/session errors can surface on Home.
  Diagnostics are redacted. Pre-save readiness now distinguishes missing key,
  missing model, local engine unavailable, no vision model, Demo-only, and a
  refused/limited/unreachable key check. Runtime provider failures now pass
  through `src/provider_health.rs`: the brain error is classified as
  `missingKey`, `invalidKey`, `quotaExhausted`, `rateLimited`,
  `modelUnavailable`, `serviceUnavailable`, or `network`. The snapshot carries
  only the category, retryability, settings flag, and a monotonic sequence -
  never raw provider text or key material. Home shows localized guidance with
  **Open Model Service** and, for transient categories only, **Retry this
  task**. Retry requires the retained submitted text, a fresh failure
  sequence, no busy controller, and no active task or Live session; submitting
  a new task or reconnecting clears stale health. A real isolated window
  exercised two paths: with the local planner unreachable, the card showed the
  network category, one retry click produced exactly one new task entry, and
  the repeated failure offered another retry; with OpenRouter selected and no
  key, the card showed the missing-key guidance with no retry button.
- **Acceptance checklist:**
  - [x] Each failure category has distinct localized guidance and a
        retry/switch action in both languages.
  - [x] Retry is limited to transient categories and is disabled while busy,
        after the failure sequence was already retried, or while a task or Live
        session is active.
  - [x] Provider health never includes key material or raw provider payloads;
        unit tests serialize the state with a secret sentinel and prove it is
        absent.
  - [x] In a real window, a provider failure shows the matching card, Open
        Model Service lands on the model page, and a repeated failure offers
        exactly one retry per failure without duplicating the task (network and
        missing-key paths; see `.scratch/provider-health-reverify/REPORT.md`).
  - [ ] A real provider 401/403, 429/quota, and model-not-found response shows
        its matching non-retryable category and guidance.

## C. Work modes, Live, Home work controls, and input shortcuts

### C1. Work modes with Live as an orthogonal overlay

- **Status / priority:** ✅ Implemented and automated; Drive + Live real
  acceptance open — **P1**
- **Mac baseline:** Dry-run, Guide, and Drive are work modes; Live is an
  independent switch that overlays them.
- **Windows current state:** Home exposes mode selection and one Live overlay
  toggle. Mode changes reconnect without replacing the mode, and Live resumes
  on the selected mode when consent and keys allow. The former standalone Live
  page is removed; Live status/transcript/consent/Stop live on Home.
- **Acceptance checklist:**
  - [x] UI/static and runtime tests cover one Home Live switch, mode
        reconnect, and Live overlay semantics.
  - [ ] Real Guide + Live and Drive + Live sessions pass with correct consent
        and Stop behavior.

### C2. Current task card, answer card, recent tasks, and Home Stop

- **Status / priority:** ✅ Implemented and automated; installed UI acceptance
  open — **P0** for Stop/state, **P1** for answer actions
- **Mac baseline:** current work/answer is visible with Stop, copy/dismiss and
  recoverable task context; recent history is reachable.
- **Windows current state:** Home renders current task state/title/notes and
  elapsed time, a transient current-answer card with Dismiss, Copy and **Insert
  into Freefall task box** plus **Insert into foreground app**, recent tasks,
  and a visible Stop control. `stop_task` stops Live, cancels controller
  work/session work, clears pending confirmation through controller state, and
  stops reply speech. Answer text is transient and not persisted.
- **Acceptance checklist:**
  - [x] Runtime tests cover active-task snapshot, cancel clearing confirmation,
        stopped state, transient answer dismissal, and no persistence of spoken
        answer text.
  - [x] UI tests assert Home Stop, answer actions, and recent-task entry points.
  - [ ] Installed window test confirms Stop interrupts task, Live, confirmation,
        and speech without killing the app.
  - [x] Insert is tested with pending-confirmation disable, Stop/reconnect
        cleanup, dry-run/deny/timeout, and a real foreground target; the
        disconnected/active guards remain covered by UI/core tests.

### C3. Configurable talk/stop/open shortcuts and always-on Esc Esc

- **Status / priority:** ◐ Shortcut actions and release-window Esc Esc verified;
  MSI-installed and forced hook-loss acceptance open — **P0**
- **Mac baseline:** talk, stop, and open-box shortcuts are configurable; Esc Esc
  is an always-on emergency stop that cannot be disabled.
- **Windows current state:** `src/shortcuts.rs` persists normalized conflict-free
  bindings; `src/hotkey.rs` registers/checks availability and polls talk,
  optional stop, and optional open actions. Stop invokes the same
  `stop_active_work` coordinator as Home; open restores the window and requests
  task-box focus. `src/emergency_stop.rs` adds the separate, non-rebindable
  app-lifetime low-level Escape observer. It ignores held-key repeat and
  Freefall-tagged synthetic input, never swallows keys, and calls the same
  coordinator. Hook-loss stops work and exits closed. Release-window tests
  verified background Esc Esc, configured talk down/up, open, configured stop,
  and app survival; see `.scratch/esc-esc-reverify/REPORT.md`.
- **Acceptance checklist:**
  - [x] Shortcut parsing, conflicts, persistence, default/reset, and secret-free
        settings are tested.
  - [x] Configured stop and open actions are wired to the real controller/session
        coordinator.
  - [ ] Verify talk, stop, and open in the rebuilt MSI-installed app while
        backgrounded.
  - [x] Implement one global Windows Esc-Esc detector that invokes the same
        unified Stop path and cannot be disabled or rebound.
  - [x] Verify the detector in the release process while backgrounded,
        including one-press, fresh-pair timing, repeat, tagged-input, and
        process-survival cases.
  - [ ] Repeat Esc Esc from the rebuilt MSI-installed app and force the hook
        message-loop failure branch in a real process.

### C4. Real Live end-to-end: Gemini, OpenAI, Qwen, devices, and video

- **Status / priority:** ◐ Real Gemini partial pass; full acceptance open —
  **P0** for one clean provider, **P1** for all three
- **Mac baseline:** real microphone, screen video, audible model reply,
  interruption, and Stop work end to end with the selected provider.
- **Windows current state and recorded evidence:**
  - Gemini Live: real credential save/use, app-owned brain, real Gemini cloud
    session, real WASAPI microphone uplink, audible output, Stop/release,
    changed screen content within one Live session, and exit cleanup are
    recorded in `.scratch/gemini-live-e2e/REPORT.md` and
    `.scratch/gemini-live-video-reverify/REPORT.md`.
  - The first Gemini video run failed; the fixed run understood both
    `MAPLE-7429` and the later `OCEAN-3856` without restarting Live.
  - Clean barge-in is not accepted: speaker output was re-captured by the
    microphone and contaminated the test. Drive + Live was not verified.
  - OpenAI Realtime and Qwen Omni have protocol/unit coverage but no recorded
    real-device end-to-end pass on Windows.
- **Acceptance checklist:**
  - [x] Automated tests cover Live-only capture cadence, stop capture, PCM
        queues, protocol adapters, interruption event handling, and release.
  - [x] Real Gemini microphone + audible output + changing screen video + Stop
        + app-owned cleanup are recorded.
  - [ ] Clean manual barge-in with headset/echo-controlled audio passes.
  - [ ] Drive + Live passes with correct authorization and stop behavior.
  - [ ] OpenAI Realtime and Qwen Omni pass real audio/screen/Stop acceptance.
  - [ ] Multi-monitor mixed scaling and physical device hot-plug pass.

### C5. Feature defaults and navigation visibility regression guard

- **Status / priority:** ✅ Implemented and automated; installed launch open —
  **P1**
- **Mac baseline:** current capabilities do not disappear because of release
  feature defaults.
- **Windows current state:** `FeatureFlags::default` enables `live_duplex`,
  `rich_overlay`, and `history_v2`. Explicit `FREEFALL_FEATURES` remains a test
  override. Current UI has six pages and no duplicate Live page.
- **Acceptance checklist:**
  - [x] Default flags and disabled-test override behavior are covered.
  - [x] Static tests assert all declared pages have pane display rules and
        current navigation contract.
  - [ ] Installed launch with environment cleared exposes and exercises all six
        pages.

## D. Voice input, speech-to-text, and spoken replies

### D1. Spoken reply output

- **Status / priority:** ◐ Implemented and automated; real speaker/cloud
  acceptance open — **P1**
- **Mac baseline:** reply speech is default off; local/system vs cloud engine,
  voice, rate, test, and immediate stop are configurable.
- **Windows current state:** Reply Voice exposes enabled switch, SAPI/offline vs
  OpenAI engine, installed system voice list, rate, test, and Stop. `speech.rs`
  uses a bounded worker/queue, SAPI selection/fallback, streaming OpenAI PCM,
  local fallback only before first audio, and generation-based immediate stop.
  PTT, Live, disable, disconnect, Stop, and controller stop routes are wired.
  Spoken text/audio are not persisted.
- **Acceptance checklist:**
  - [x] Default-off, voice enumeration/selection/fallback, queue bounds,
        streaming PCM, pre-audio fallback, malformed response handling, and
        stop-generation invalidation have automated coverage.
  - [x] Static/runtime tests verify speech stops for PTT, Live, disable,
        disconnect, Stop, and no transcript/audio persistence.
  - [ ] Real SAPI playback, real OpenAI cloud playback, physical speaker
        switching, and stop latency are recorded.

### D2. Microphone device selection and unplug fallback

- **Status / priority:** ◐ Implemented and automated; physical device
  acceptance open — **P1**
- **Mac baseline:** input device choice persists and falls back safely when the
  selected device disappears.
- **Windows current state:** `src/audio_win/microphone.rs` implements stable
  endpoint IDs, duplicate-name disambiguation, versioned selection,
  system-default choice, fallback, and restoration. WASAPI capture enumerates
  active endpoints; `WasapiDuplex` selects by ID, polls hot-plug, reports
  fallback/restored status, and reopens capture safely. Reply Voice exposes the
  picker and effective-device/fallback notice. Tauri and runtime wiring use the
  selected route for PTT/Live.
- **Acceptance checklist:**
  - [x] Resolution, persistence, duplicate names, malformed settings, fallback,
        and restore logic have unit coverage.
  - [x] UI/static tests verify picker, persistence through backend, fallback
        label, and no browser-storage device preference.
  - [ ] Real unplug/replug while PTT/Live runs falls back, restores, and leaves
        no half-open capture stream.
  - [ ] Restart persistence and selected-device hot swap are recorded on real
        hardware.

### D3. Speech-to-text mode, language, local model lifecycle, and cloud key

- **Status / priority:** ◐ Implemented and real-window verified with the
  bundled runtime; real microphone/cloud audio acceptance and final MSI
  lifecycle remain open — **P1**
- **Mac baseline:** local/cloud STT choice, language selection, local model
  list/download/remove/cancel, and cloud credential behavior.
- **Windows current state:** Reply Voice contains a separate speech-input card
  with Off, OpenAI, Gemini, DeepSeek, and on-device modes plus the same
  validated language list as Mac. `src/stt_settings.rs` persists only mode,
  provider, language, and a whitelisted local model; it never stores a key.
  `src/stt_credentials.rs` gives each cloud STT provider an independent
  Credential Manager slot and environment name. `src/local_stt.rs` discovers
  the bundled Python runtime, reports unavailable states, drives the four
  Mac models, exposes download progress/cancel/remove, and strips inherited
  API keys from model-management children. The Windows brain package now
  carries the `local-stt` extra and its pinned Windows dependencies.

  The app passes `FREEFALL_STT`/`FREEFALL_STT_LANGUAGE` and only the selected
  cloud STT key to an app-owned brain. Saving a changed mode stops active
  push-to-talk/Live capture and restarts that brain; it does not restart an
  external brain. Cloud modes add `stt:openai`, `stt:google`, or
  `stt:deepseek` to the exact disclosure set immediately. On-device mode
  visibly explains that Live stays off, matching Mac's rule that Live may not
  stream microphone audio while on-device STT is selected.

  Recorded verification covers a bundled runtime, real model download/hash,
  offline transcription of the WAV fixture, real-window save/restart,
  independent-key save/clear, disclosure refresh, missing-runtime handling,
  and ownership cleanup. It does not yet prove a real push-to-talk utterance
  through the Windows capture path, a real cloud STT request, interactive
  cancel/removal timing, or the final MSI on a clean machine.
- **Acceptance checklist:**
  - [x] Language choices are allowlisted and normalized, reach the brain
        environment, and survive an isolated real-window restart.
  - [x] A real staged bundled runtime reports model status, downloads and
        verifies `whisper:small`, and transcribes `en_open_type.wav` offline as
        “Open the notes fixture and type Hello.”
  - [x] The staged runtime removes a model and reports it missing; restoration
        returns it to ready. The Windows lockfile and stage import gate include
        ONNX Runtime, `onnx_asr`, NumPy, and the Windows-only dependency.
  - [x] Real-window validation shows the ready model, progress/control surface,
        language selection, persisted mode, and explicit “Live stays off”
        notice for on-device STT.
  - [x] Cloud STT keys use three independent Windows Credential Manager slots;
        a dummy in-app save created only `Freefall/stt-openai-api-key`, the UI
        cleared the input, and an in-app clear removed the credential. The log
        and settings file contained no key value.
  - [x] Selecting cloud STT immediately changed Home to “OpenAI（语音输入）”
        and required fresh disclosure in the real window.
  - [x] A changed setting stopped PTT capture, logged `hotkey_up`, and restarted
        an app-owned brain; closing the process removed that owned brain.
  - [x] With no supported bundled runtime, the local option is disabled and
        the UI explains that the complete Windows package must be reinstalled;
        no download is offered.
  - [ ] Hold-to-talk with a real microphone in the installed app reaches the
        selected local model and produces the task text without releasing or
        duplicating audio.
  - [ ] Real OpenAI, Gemini, and DeepSeek STT requests succeed, report
        authentication/quota failures safely, and never leak another slot's
        key.
  - [ ] Interactive download cancel/remove and concurrent actions are exercised
        through the real window, including a mode that is active during removal.
  - [ ] Final clean-machine MSI install proves the bundled runtime, all four
        model paths, and restart recovery without the repository.

## E. Settings, safety, privacy, memory, startup, updates, diagnostics, tray

### E1. Safety controls: confirmations, countdown, Drive consent, pointer tolerance, Esc twice

- **Status / priority:** ◐ Core safety implemented/automated; Esc Esc and real
  behavior acceptance open — **P1**
- **Mac baseline:** confirm-risky, bounded countdown, independent Drive consent,
  pointer tolerance, and always-on Esc Esc.
- **Windows current state:** System Status exposes ordinary-risk confirmation
  and a 1–10 second countdown. `src/safety_settings.rs` persists/clamps safe
  defaults. Confirmation setting applies on the next session; countdown is sent
  to the current session immediately. Shared client/core now carries both
  fields and auto-denies an unanswered confirmation at the shorter client
  deadline. Drive has separate consent. The UI explicitly documents that
  Windows has no equivalent configurable pointer tolerance. Esc Esc is covered
  in shared core, but the installed global Windows hook is not verified as C3
  notes.
- **Acceptance checklist:**
  - [x] Store defaults/clamp/malformed-file behavior and UI validation are
        automated.
  - [x] Runtime wiring covers confirmation enable and live countdown update.
  - [x] Core test proves an unanswered confirmation is denied, not approved,
        after the client limit.
  - [x] Pointer-tolerance unsupported status is explicit in UI/documentation.
  - [x] Isolated real session verified the risky Insert confirmation, explicit
        approve/deny, 10-second auto-deny timeout, and independent Drive
        consent on the Windows app.
  - [ ] Installed global Esc Esc and the on/off confirmation setting remain to
        be repeated on the release build.

### E2. Privacy and capture policy

- **Status / priority:** ◐ Partial — **P1**
- **Mac baseline:** a privacy surface explains what leaves the machine,
  supports whole-screen vs target/private capture policy, Freefall overlay
  visibility, password-manager protection, memory/notes disclosure, and
  permission recovery.
- **Windows current state:** Home selects whole-screen vs private/background
  target. Screen Teaching controls whether model-visible drawings enter
  captures; private mode forces drawing capture off. Password-manager masking
  is hard-coded on and fails closed. Native overlay uses
  `WDA_EXCLUDEFROMCAPTURE` when its UI must be excluded. Recipient disclosure is
  implemented. System Status contains a localized **Privacy & capture** card
  driven by `privacy_policy.rs`: it reports the effective connection state,
  work mode, capture source, annotation sharing, overlay exclusion, and the
  fail-closed password-manager policy, with direct links to source and
  annotation controls. It reports policy, not an attestation that a particular
  capture frame excluded every password manager. A disconnected session now
  shows a dedicated recovery card with **Open System Status** (the capability
  checks) and **Reconnect** actions. The selected mode and Live configuration
  are left unchanged, while live audio stops with the lost connection instead
  of remaining dangling.
- **Acceptance checklist:**
  - [x] Private target selection and drawing-capture gating are wired.
  - [x] Password-field masking is fail-closed; overlay capture affinity is
        applied through Win32.
  - [x] Static/runtime tests cover private/mode/drawing capture interactions.
  - [x] System Status shows the effective runtime capture policy, source,
        overlay/annotation behavior, and fail-closed password-manager state.
  - [ ] Real-window capture proves private target scope excludes unrelated
        windows, password managers are masked, and policy changes reconnect
        safely before the next frame.
  - [x] A disconnected or capture/permission-interrupted session exposes a
        concrete recovery card with direct System Status and reconnect actions.
        The real window check used an induced local brain socket loss; the
        forced capture-specific case remains tracked under A4.

### E3. Memory and per-app notes

- **Status / priority:** ✅ Implemented and automated; installed persistence
  acceptance open — **P1**
- **Mac baseline:** memory can be enabled, inspected, and cleared; per-app notes
  can be listed, added, removed, and sent only in the matching app context.
- **Windows current state:** `src/memory_store.rs` and `src/app_notes.rs` use
  bounded local stores and secret/control-character filtering.
  `src/content_settings.rs` persists independent default-on switches.
  System Status exposes inspect/clear, add/remove/clear notes, and warnings.
  Session wiring sends memory only for active user-origin tasks, deduplicates
  by task ID, clears current session context immediately, and sets `app_notes`
  for the next session. Notes remain local and apply only to the matching app
  context; they do not disable confirmations.
- **Acceptance checklist:**
  - [x] Memory bounds/deduplication/secret filtering/atomic storage and
        per-app note normalization/limits have unit coverage.
  - [x] Session tests verify memory set/clear and app-note enable forwarding;
        static tests verify UI/command wiring and no browser storage.
  - [x] Clearing memory updates the active session without restart.
  - [ ] Real-window persistence across restart, disabled-without-delete behavior,
        and app-note next-session activation are recorded.
  - [ ] Sensitive-text interactive tests confirm passwords/task secrets do not
        enter memory or notes.

### E4. Launch at login, updates, installation, and rollback

- **Status / priority:** ◐ Current-user launch-at-login implemented/automated;
  signed updates and rollback missing — **P2**
- **Mac baseline:** launch at login plus opt-in signed update check/install and
  rollback.
- **Windows current state:** MSI install/uninstall packaging exists. System
  Status exposes **Start Freefall after signing in to Windows**. It uses only
  the current user's `HKCU` Run entry, invokes the installed executable with
  `--startup`, stays hidden in the tray, repairs a stale install path, and is
  idempotent on enable/disable. There is still no update endpoint/check,
  Authenticode verification of the Freefall MSI, signed installer download,
  version rollback, or in-use update flow.
- **Acceptance checklist:**
  - [x] Current-user open-at-login registration, stale-path repair, hidden
        startup contract, and idempotent disable are implemented/tested.
  - [ ] Real sign-out/sign-in starts the installed build in the tray, and the
        UI switch turns it off cleanly.
  - [ ] Update checks remain off until explicit opt-in or click.
  - [ ] A Freefall-signed MSI is verified before install; failure preserves the
        current version.
  - [ ] Rollback restores the prior version while preserving settings/history.

### E5. User-facing diagnostic report and About/version

- **Status / priority:** ✅ Implemented and automated; real clipboard
  acceptance open — **P2**
- **Mac baseline:** About/version plus user-copied redacted diagnostics.
- **Windows current state:** System Status has About/app version and **Copy
  diagnostic report**. `src/diagnostic_report.rs` emits bounded fixed facts and
  exact-whitelisted event names only; raw log details are excluded so error
  text cannot bypass redaction. Clipboard success/failure has explicit feedback,
  and all labels are bilingual. Existing controller acceptance tests continue
  to verify task/screen/transcript/key sentinels do not enter logs/history.
- **Acceptance checklist:**
  - [x] Unit test injects task, error-detail, and secret sentinels into logs and
        proves none enter the report; 60-line and character bounds are tested.
  - [x] Static safety tests verify exact event whitelist, no prefix wildcard,
        explicit copy action, and localized result strings.
  - [ ] In a real Windows window, copy succeeds, contains expected facts/event
        names, and reports busy-clipboard failure without false success.

### E6. Tray status, activity, menu actions, and reopen behavior

- **Status / priority:** ◐ Implemented/automated; real tray interaction open —
  **P2**
- **Mac baseline:** status item reflects idle/running/activity, with settings,
  update, and quit actions; reopen focuses the command box.
- **Windows current state:** startup hidden, close-to-tray, left-click restore,
  and a native tray menu with Open, Stop, History, Model Service, System
  Status, and Quit are wired. `tray_presence.rs` derives sensitive-text-free
  status/tooltips from idle, task, Live, and pending-confirmation priority; the
  menu Stop uses the same coordinator as Home. A configured open shortcut
  restores and focuses the existing task composer. Update still has no action
  because update support is not implemented.
- **Acceptance checklist:**
  - [x] Hidden startup, close-to-tray, left-click reopen, and Open/Quit menu
        wiring exist and are covered by UI/probe tests.
  - [x] Tray tooltip/menu reflects task/Live/confirmation/error state without
        sensitive text.
  - [x] Tray Stop is wired to the same coordinator as Home.
  - [x] Reopen restores/focuses the existing task composer.
  - [ ] Installed-window acceptance covers real tray hover, right-click menu,
        left-click restore, Stop, navigation, and Quit.

## F. History, overlay, teaching, and Windows-only strengths

### F1. Task history: grouping, search, detail, clocks, replay, and copy log

- **Status / priority:** ✅ Implemented and automated; installed persistence
  acceptance open — **P1**
- **Mac baseline:** local grouping/search/detail, notes, six timing clocks,
  dry-run replay, and copyable redacted log.
- **Windows current state:** `src/history.rs` provides versioned atomic storage,
  redaction, six clocks, confirmation wait timing, search, interrupted-task
  recovery, dry-run-only replay, and redacted logs. The dedicated History page
  groups/search/selects records and exposes replay/copy; Home has Recent tasks.
- **Acceptance checklist:**
  - [x] Persistence, schema refusal, secret redaction, timing, recovery,
        replay-only-dry-run, and redacted log have unit tests.
  - [x] Static/UI tests cover History navigation, grouping/search/detail,
        six clocks, replay, and copy.
  - [ ] Installed build persists across restart and groups by local date.
  - [ ] Replaying an old dry-run task never executes real input or bypasses
        confirmation/privacy gates.

### F2. Screen annotations, answer cards, clear, dismiss, and Insert

- **Status / priority:** ◐ Overlay core and cross-app Insert implemented;
  isolated real-window Insert verified; real-monitor overlay and wider target
  app coverage open — **P1**
- **Mac baseline:** annotate the screen, show answer card, clear/dismiss, and
  insert an answer safely when a target is valid.
- **Windows current state:** native Direct2D/Win32 overlay accepts circles,
  arrows, rectangles, text, highlights, marker/pen strokes, teaching steps,
  cards, clear, pause/resume, and password masks. Answer-card hit regions
  support copy/dismiss and fail without stealing focus. Home's answer card can
  insert text into Freefall's own task box, and "插入到前台应用" sends a
  privacy-gated `type` command through the normal mode/confirmation path.
  Insert is unavailable while a task or confirmation is active, fails closed
  on Stop/reconnect/dangerous text/wrong private target, and returns focus to
  the previously active app. The real-window check inserted into an isolated
  Win32 text field with confirmation enabled; dry-run, deny, timeout, Stop and
  reconnect paths were also exercised.
- **Acceptance checklist:**
  - [x] Shape rendering/parsing, card actions, hit regions, focus-preserving
        interaction probes, password-mask fail-closed behavior, and overlay
        capture-affinity have automated/probe coverage.
  - [x] Circle/arrow/text/highlight/pen clear/dismiss/copy paths are present.
  - [x] Saved annotations exclude cards, answers, transcripts, and secrets.
  - [ ] Real monitors verify shape placement, clear/dismiss, click-through, and
        overlay exclusion.
  - [x] Cross-app Insert is privacy-gated, uses the brain safety/mode gate,
        returns to the previous foreground app, and has a real isolated-window
        success test plus dry-run/deny/timeout/Stop/reconnect checks.
  - [x] Insert is disabled during a pending confirmation and fail-closed on
        active work, dangerous text, wrong private target, Stop, or reconnect.
  - [ ] Verify Insert in additional real target apps (browser, Office, Electron)
        and with password/private-target UI states on the final installed build.

### F3. Windows additions that must be preserved

- **Status / priority:** ✅ Windows-specific value — **Preserve**
- **Windows additions:** multi-step teaching and previous/next restoration,
  saved annotation restore across restart, resizable/collapsible sidebar with
  accessible tooltip, bilingual Chinese/English UI, optional non-bundled
  Magpie, three separately saved Live provider keys, Home current-answer card,
  and the dedicated Task History page.
- **Acceptance checklist:**
  - [x] UI/static tests cover teaching navigation, annotation save/restore/
        delete, bilingual catalogs, sidebar controls, optional Magpie, and
        three Live key fields.
  - [x] Feature defaults keep Live, rich overlay, and history enabled.
  - [ ] New parity work does not remove or bury these features behind test-only
        environment flags.

## Evidence map and remaining real-window gates

Primary automated/static evidence:

- `clients/core/tests/session_fake.rs`
- `clients/windows-app/src/*_tests` and unit-test modules in `src/*.rs`
- `clients/windows-app/ui/i18n.test.cjs`
- `tests/test_live.py`, `tests/test_live_duplex.py`,
  `tests/test_gemini_providers.py`, `tests/test_windows_app_msi_brain.py`
- `clients/windows-app/docs/diagnostics-whitelist.md`
- `clients/windows-app/packaging/README.md`

Recorded real acceptance:

- `.scratch/gemini-live-e2e/REPORT.md` — first real Gemini audio/session/Stop
  run; initial pure-Live video failed and exposed the capture gate.
- `.scratch/gemini-live-video-reverify/REPORT.md` — fixed real Gemini video run
  with changing screen content, Stop/release, and app-owned cleanup. Clean
  barge-in and Drive + Live remain explicitly unverified.
- `.scratch/d3-stt-reverify/REPORT.md` — staged on-device STT runtime, real
  model install/offline transcription, isolated real-window settings/restart,
  independent cloud-key slots, disclosure refresh, and missing-runtime UI.

Still required outside automated tests:

- fresh clean-machine MSI install, WebView2-missing install, upgrade/uninstall,
  signing/AV/ICE disposition, and first-launch timing;
- real onboarding, consent invalidation, System Status and clipboard flows;
- real SAPI/OpenAI speech playback, real push-to-talk/cloud STT audio, and
  physical microphone/speaker hot-plug;
- clean Gemini barge-in, Drive + Live, OpenAI Realtime, Qwen Omni, multi-monitor
  mixed scaling, and high-noise/echo-controlled audio;
- real logout/login startup for the installed build (E4 code is wired), signed
  update/rollback, and real tray interaction (E6 code is wired).
