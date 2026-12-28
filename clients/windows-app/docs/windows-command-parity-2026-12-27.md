# Windows command execution parity — 2026-12-27

Reference: `app/Sources/FreefallCore/Commands.swift`,
`app/Sources/FreefallClient/ClientSession.swift` and `Executor.swift`.
Scope: shared client protocol/session and Windows native execution. This is a
source and automated-test audit, **not a claim of full real-device acceptance**.

## Command coverage

| Mac/brain command | Windows execution path | Status |
|---|---|---|
| move, click, double, drag, scroll | Frame mapping -> SendInput in Drive; target-bound messages in Background | Mac has / Windows has |
| type, press, hold, release; hold/release mouse; release all | Native keyboard/mouse events, layout-aware held-key tracking and release | Mac has / Windows has |
| press/click #N, focus #N, type #N | Revalidate target identity and element snapshot -> UI Automation | Mac has / Windows has |
| element fast safety path (`ax_only`) | Failed native accessibility action returns `ax_focus_failed`; no pixel/key fallback until the brain rechecks the line | Mac has / Windows has |
| normal checked element without a native action | Revalidated element center -> normal native pixel/key path; stale/secure/permission refusals never fall back | Mac has / Windows has |
| open app/folder/file/URL | `WinInput::open` -> native ShellExecute/Start menu resolution | Mac has / Windows has |
| copy X Y W H | Brain-provided PNG preserved on wire -> bounded decode -> WIC -> native CF_DIB clipboard | Mac has / Windows has |
| wait | Nonblocking session wake; Stop can interrupt | Mac has / Windows has |
| inspect, say, done, task, note | Brain-owned operations; the client acknowledges without OS input | Mac has / Windows has |
| point/element point, circle, arrow, highlight, box, ellipse, line, stroke, step, label, card, text, pen, marker, erase, answer, clear, ink | Shared Show lines -> Windows app native overlay | Mac has / Windows has |

Every verb in the Mac grammar and in the Python brain's grammar now has a
Windows equivalent that is reachable from a real `computer.commands` batch.

## Gaps closed in this pass

- **`copy` reaches the model on Windows.** The brain listed `copy X Y W H` in
  the prompt for macOS app clients only, so a Windows client was never told
  the command existed even though the client could run it. The Windows
  prompt now lists it with the shortcut that is on this computer
  (`press ctrl+v`).
- **`open` reports what it opened.** The Mac client returns
  `observed.open` (`app`/`folder`/`url`/`draft`) and, in Drive,
  `observed.opened_app`. The Windows client returned only `via`, so the
  brain could not name the app it had just opened and kept re-opening it in
  Background mode. The Windows client now reports both, through a new
  `Input::open_detailed` seam.
- **The Guide refusal reaches the user.** Windows refused acting lines in
  Guide with `bad_command: guide mode never acts`; the brain only recognizes
  the `guide_mode` prefix it uses for the Mac client, so the refusal read as
  a protocol error. It is now the same string as the Mac client's.
- **`copy` failures use the Mac's wording** (`bad_command: copy came without
  a picture`, `copy_failed`), so the model sees one reason in both clients.
- **The picture's declared size bounds the decode.** `image.width` and
  `image.height` are kept on the wire and refused before the PNG is decoded
  when they are zero or beyond the native size bound.
- **The clipboard owner window is a real registered class** with a window
  procedure, not the `STATIC` control class, and a busy clipboard is retried
  for a moment instead of failing the line outright.
- **`WireCommand` and `Commands` are checked against
  `protocol/freefall-protocol.v1.json`.** The brain-to-client direction had
  no schema conformance test; `Commands` was also missing the schema's
  `turn` field.

## Earlier changes this pass builds on

- `WireCommand` retains `image.png` and `ax_only`, which were silently
  discarded before reaching the Windows executor.
- `copy` is an acting command: Guide refuses; Dry-run validates the supplied
  crop and reports a plan; Drive/Background write only that crop. No
  additional screenshot is taken. Limits match the Mac PNG bound (12 MiB);
  the native decode also bounds dimensions and decoded pixel count. A
  message-only owner window permits a real clipboard write without
  displaying or focusing a window.
- Only explicit native-action failure/unavailability permits element
  fallback. Identity, stale-target, disabled, password, and Background-focus
  checks still refuse before input. A fast-path refusal uses the brain's
  existing `ax_focus_failed` recovery signal.
- Pointer takeover settings now reach the actual shared arbiter and native
  hook positions, rather than being an unused settings module. Thresholds
  match Mac: Sensitive = 2 moves/0.25 s; Standard = 3/0.25 s; Assistive =
  3/0.5 s and 48 coordinate units. Unknown coordinates retain fail-safe
  takeover. Background uses Standard; clicks, keys and Esc remain immediate.

## Automated verification

`cargo test --manifest-path clients/Cargo.toml --workspace --no-fail-fast`
passed: core 83 unit + 40 session + 11 + 4 schema tests; protocol 5 unit +
6 schema tests; windows 92 library tests and 10 desktop E2E tests.

`cargo check --manifest-path clients/Cargo.toml --workspace --all-targets` and
`cargo check --manifest-path clients/windows-app/Cargo.toml --all-targets`
passed, including the native WIC/clipboard code and the position-carrying
mouse hook.

`pytest tests/test_background_recovery.py tests/test_brain.py
tests/test_gate_round4.py` passed. The prompt change is covered by
`tests/test_background_recovery.py`.

The desktop E2E tests in the windows crate return immediately because their
explicit real-desktop opt-in was not set; their green result is **not
real-device evidence**.

## Required real acceptance

The single desktop owner must exercise the rebuilt app with the real brain and
provider: native app/URL/folder opening; actual pointer/keyboard effects;
element execution and fallback in real apps; cropped-image copy and paste;
visual overlay placement; pointer thresholds on physical hardware; all four
modes and Live.

Full product parity also depends on the separate five-module app integration,
provider credentials, hardware/release assets, and the final E2E report.

## Known limits of this audit

- The copy path is verified by unit tests and by reading the WIC/clipboard
  code; whether a picture lands on the Windows clipboard and pastes into a
  real application is only settled by the desktop acceptance run.
- The `open` kind and app name are derived from what the Windows resolver
  found (a link, a known folder, a path, a Start menu shortcut). A shortcut
  whose display name differs from the app's window title reports the
  shortcut's name.
- `type #N` replaces the field's whole value through the value pattern
  rather than the Mac client's selection-preserving insert. The Mac client
  also verifies the insert landed; Windows does not read the value back
  after the set.
- The Windows client has no equivalent of the Mac client's selection
  tracking (`selectAll`/`replaceSelection`), so a select-all then type
  sequence replaces the field's value instead of the selection.
