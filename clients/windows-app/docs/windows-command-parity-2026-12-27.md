# Windows command execution audit — 2026-12-27

Reference: `app/Sources/FreefallCore/Commands.swift`,
`app/Sources/FreefallClient/ClientSession.swift` and `Executor.swift`.
Scope: shared client protocol/session and Windows native execution. This is a
source and automated-test audit, **not a claim of full real-device acceptance**.

| Mac/brain command | Windows execution path | Current evidence |
|---|---|---|
| move, click, double, drag, scroll | Frame mapping → SendInput in Drive; target-bound messages in Background | Existing backend/unit coverage; actual app acceptance remains separate |
| type, press, hold, release; hold/release mouse; release all | Native keyboard/mouse events, layout-aware held-key tracking and release | Existing backend/unit coverage |
| press/click #N, focus #N, type #N | Revalidate target identity and element snapshot → UI Automation | Existing coverage; native failures now follow Mac fallback contract |
| element fast safety path (`ax_only`) | Failed native accessibility action returns `ax_focus_failed`; no pixel/key fallback until brain rechecks | New protocol round-trip and session regression |
| normal checked element without native action | Revalidated element center → normal native pixel/key path; stale/secure/permission refusals never fall back | New session regression; real target-app verification outstanding |
| open app/folder/file/URL | Existing `WinInput::open` → native ShellExecute/Start menu resolution | Existing exact-shortcut/URL tests; real application results belong to E2E report |
| copy X Y W H | Brain-provided PNG preserved on wire → bounded decode → WIC → native CF_DIB clipboard | New grammar, wire, mode and malformed-image regression; real clipboard/paste acceptance outstanding |
| wait | Nonblocking session wake; Stop can interrupt | Existing session tests |
| inspect, say, done, task, note | Brain-owned operations; client acknowledges without OS input | Existing protocol/session behavior |
| point/element point, circle, arrow, highlight, box, ellipse, line, stroke, step, label, card, text, pen, marker, erase, answer, clear, ink | Shared Show lines → Windows app native overlay | Existing overlay integration; physical display placement acceptance outstanding |

## Changes in this audit

- `WireCommand` now retains `image.png` and `ax_only`, which were silently
  discarded before reaching the Windows executor.
- `copy` is an acting command: Guide refuses; Dry-run validates the supplied
  crop and reports a plan; Drive/Background write only that crop. No additional
  screenshot is taken. Limits match the Mac PNG bound (12 MiB); native decode
  also bounds dimensions and decoded pixel count. A message-only owner window
  permits a real clipboard write without displaying or focusing a window.
- Only explicit native-action failure/unavailability permits element fallback.
  Identity, stale-target, disabled, password, and Background-focus checks still
  refuse before input. A fast-path refusal uses the brain's existing
  `ax_focus_failed` recovery signal.
- Pointer takeover settings now reach the actual shared arbiter and native
  hook positions, rather than being an unused settings module. Thresholds match
  Mac: Sensitive = 2 moves/0.25 s; Standard = 3/0.25 s; Assistive = 3/0.5 s and
  48 coordinate units. Unknown coordinates retain fail-safe takeover. Background
  uses Standard; clicks, keys and Esc remain immediate.

## Automated verification

`cargo test --manifest-path clients/Cargo.toml -p freefall-client-core -p freefall-protocol --no-fail-fast`
passed: core 83 unit + 39 session + 4 schema tests; protocol 5 unit + 5 schema tests.

`cargo check --manifest-path clients/Cargo.toml -p freefall-windows --lib` passed,
including native WIC/clipboard code and position-carrying mouse hook.

Earlier Windows library run passed 92 unit tests. Desktop E2E tests in that
command returned immediately because their explicit real-desktop opt-in was not
set; their green result is **not real-device evidence**.

## Required real acceptance

The single desktop owner must exercise the rebuilt app with the real brain and
provider: native app/URL/folder opening; actual pointer/keyboard effects; element
execution and fallback in real apps; cropped-image copy and paste; visual overlay
placement; pointer thresholds on physical hardware; all four modes and Live.
Full product parity also depends on the separate five-module app integration,
provider credentials, hardware/release assets, and the final E2E report.
