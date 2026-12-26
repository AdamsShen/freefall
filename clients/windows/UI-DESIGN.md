# Freefall Windows UI

This document records the StarDive-inspired visual refresh of the native
Freefall Windows client. It is a design reference, not a pixel-for-pixel copy
of StarDive.

## Evidence

The local StarDive `0.0.22.0` installation was inspected read-only with REA.
The main `StarDiveDesktop.exe` is an x86-64 PE built with Tauri and WebView2.
REA identified the artifact and confirmed that its installer and running
processes did not need to be modified.

The embedded Tauri frontend was recovered from Brotli-compressed assets:

- `index.html`
- `style.css`
- `app.js`
- `ink.html`
- `ink.js`
- `island.html`

Native machine-code decompilation was not performed: this machine has no REA
native decompiler provider configured (Ghidra / IDA), and installing one was
not requested. The visual analysis comes from the shipped frontend resources,
which are the actual source of the desktop window styling.

## Extracted visual language

StarDive uses two related surfaces:

- The settings window is warm and quiet: `#fcfbf9` canvas, `#f2f1ed` side
  rail, `#e6e3df` hairlines, dark slate text, white cards, and a restrained
  teal accent (`#006983`) with pale cyan wash (`#dff6fb`).
- The floating indicator is a compact dark navy pill with an orange/blue
  orbit, reserved for the always-on-top voice state.

The settings window uses a fixed two-pane hierarchy, 13-20 px type, 14-16 px
card radii, 8-10 px control radii, segmented controls, status badges, and
generous section spacing. Motion is short and functional rather than
decorative.

## Freefall adaptation

Freefall keeps its existing Rust / Win32 implementation and system title bar.
The task and settings views share one shell:

- 248 px warm gray sidebar with the Freefall brand, Task and Settings
  navigation, service status, and an explicit Quit action.
- Warm ivory main canvas with an 86 px header and a restrained teal primary
  action.
- A task view with a prompt card, four-option execution-mode segment, target
  card, and a step timeline. Confirmations and warnings appear as amber
  in-card banners instead of expanding the window.
- A settings view with separate cards for model configuration, automation
  permissions, and voice shortcut, followed by diagnostic status.
- Native edit, combo-box, checkbox, and list-box behavior is retained for
  keyboard access and Windows assistive technology. Custom drawing is limited
  to backgrounds, buttons, cards, and the step list.
- The app manifest opts into Common Controls v6 so combo boxes and checkboxes
  use the current Windows theme without replacing their native behavior.

The existing execution modes, confirmation timeout, voice controls, settings,
menus, tray behavior, and brain protocol do not change.

## Window rules

- Initial outer size: 1200 x 900 px.
- Minimum outer size: 1080 x 900 px.
- The system title bar and caption buttons remain native.
- Standard Windows menu accelerators and `Alt+F4` retain their normal meaning.
- Closing the window continues to hide Freefall to the notification area;
  Quit remains explicit.
- Text and contours use Segoe UI Variable with high-contrast dark text and
  visible keyboard focus. The type scale is 17 px for body and controls,
  15 px for captions, and 27 px for page and brand titles.

## Implementation checklist

- [x] Add the shared warm canvas, sidebar, card, line, accent, and warning
  tokens.
- [x] Replace the fixed 480 x 780 layout with a resizable two-pane shell.
- [x] Redesign the task view and retain every existing control and command.
- [x] Redesign settings as grouped cards instead of one stacked form.
- [x] Draw the step log as a readable timeline and preserve confirmation
  countdowns.
- [x] Verify keyboard focus, disabled controls, warnings, and confirmation
  banners.
- [x] Build, run the Windows tests, and inspect a real application screenshot.
- [x] Increase the window, sidebar, controls, spacing, timeline rows, and type
  scale for comfortable reading without introducing overlap.
