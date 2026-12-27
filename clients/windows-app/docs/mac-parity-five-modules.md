# Five Mac-parity modules (backend ready, integration pending)

These five independent Rust modules are implemented and unit-tested, but are not
yet wired to Tauri commands, UI, onboarding, or app lifecycle:

1. `src/chatgpt_plan.rs` — ChatGPT-plan status classification, trusted Windows
   ACL executable discovery, trimmed child environment, bounded status probe,
   cancellable `codex login` manager with OpenAI-only sign-in URL extraction.
2. `src/ollama_lifecycle.rs` — loopback-only Ollama start/reuse/cleanup and
   bounded vision-model pull with cancel and secret-stripped child environment.
3. `src/demo_first_task.rs` — offline Demo first task preparation restricted to
   dry-run/Guide with Live, Drive, and cloud disabled.
4. `src/pointer_tolerance.rs` — `sensitive` / `standard` / `assistive`
   persistence, effective mode (background always standard), and pointer-motion
   takeover decision.
5. `src/update_manager.rs` — opt-in daily check state, signed-offer validation,
   SHA-256 and Authenticode verification hook, MSI staging/install/rollback
   state, and report parsing.

Verification: `cargo test --manifest-path clients/windows-app/Cargo.toml --bin freefall-windows-app` compiles and passes all 19 tests in these modules. The
only failing test in the full binary is
`runtime_tests::orb_voice_obeys_consent_connection_and_live_boundaries`, which
comes from the shared `src/main.rs` / `src/runtime.rs` changes owned by the
startup-orb/mic-fix work and is outside these five modules.

Integration gates still required before claiming Mac parity:

- Wire Tauri commands and bilingual UI in the shared files once available.
- Pass a real trusted Codex CLI sign-in and `chatgpt:` planning turn; never read
  or log credentials.
- Start local Ollama and pull a real vision model with the installed runtime.
- Run the visible Demo first task through onboarding before any key is saved.
- Exercise pointer takeover on real hardware in all three tolerances.
- Verify signed MSI update, downgrade refusal, and rollback on an installed
  build with real Authenticode-signed assets.
