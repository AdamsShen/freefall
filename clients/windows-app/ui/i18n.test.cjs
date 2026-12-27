const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const catalog = require("./i18n-catalog.js");
const i18n = require("./i18n.js");
const liveSettings = require("./live-provider-settings.js");

function placeholders(message) {
  return [...message.matchAll(/\{([a-zA-Z0-9_]+)\}/g)].map((match) => match[1]).sort();
}

test("Chinese and English catalogs contain the same non-empty keys and placeholders", () => {
  assert.deepEqual(Object.keys(catalog.languages).sort(), ["en-US", "zh-CN"]);
  const chinese = catalog.languages["zh-CN"];
  const english = catalog.languages["en-US"];
  assert.deepEqual(Object.keys(english).sort(), Object.keys(chinese).sort());
  for (const key of Object.keys(chinese)) {
    assert.equal(typeof chinese[key], "string", `${key} must be a string in zh-CN`);
    assert.ok(chinese[key].trim(), `${key} must not be empty in zh-CN`);
    assert.equal(typeof english[key], "string", `${key} must be a string in en-US`);
    assert.ok(english[key].trim(), `${key} must not be empty in en-US`);
    assert.deepEqual(
      placeholders(english[key]),
      placeholders(chinese[key]),
      `${key} must use the same interpolation variables in both languages`,
    );
  }
});

test("required settings and feature areas are covered", () => {
  for (const key of [
    "settings.language.label",
    "settings.language.system",
    "settings.language.zhCN",
    "settings.language.enUS",
    "settings.language.current",
    "about.copy",
    "about.privacy",
    "privacy.scope.single",
    "privacy.passwords.enforced",
    "startupRegistration.enabled",
    "startupRegistration.repair",
    "common.expand",
    "common.collapse",
    "nav.home.aria",
    "nav.sidebar.expand",
    "nav.sidebar.collapse",
    "home.consent.granted",
    "live.phase.awaiting_consent",
    "speech.help.cloud",
    "liveSetup.status.notConfigured",
    "liveSetup.key.help",
    "liveSetup.error.invalid",
    "liveSetup.provider.gemini",
    "liveSetup.provider.openai",
    "liveSetup.provider.qwen",
    "planningModel.provider.openrouter",
    "planningModel.provider.openai",
    "planningModel.provider.anthropic",
    "planningModel.provider.gemini",
    "planningModel.provider.deepseek",
    "planningModel.provider.local",
    "planningModel.provider.magpie",
    "planningModel.provider.demo",
    "planningModel.key.label",
    "planningModel.help",
    "planningModel.readiness.status.ready",
    "planningModel.readiness.status.localNoVisionModel",
    "planningModel.readiness.action.selectVisionModel",
    "overlay.saved.deleted",
    "overlay.teaching.current",
    "history.copyFailed",
    "history.stepStatus.done",
    "system.hotkey.listening",
    "ptt.recording",
    "footer.quit",
  ]) {
    assert.ok(catalog.languages["zh-CN"][key], `missing Chinese catalog key ${key}`);
    assert.ok(catalog.languages["en-US"][key], `missing English catalog key ${key}`);
  }
});

test("every declared navigation pane has a matching display rule", () => {
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const styles = fs.readFileSync(path.join(__dirname, "styles.css"), "utf8");
  const paneMeta = app.match(/const paneMeta = \{([\s\S]*?)\n\};/)?.[1] ?? "";
  const panes = [...paneMeta.matchAll(/^\s{2}([a-z]+):/gm)].map((match) => match[1]);
  assert.ok(panes.length >= 6);
  for (const pane of panes) {
    assert.match(
      styles,
      new RegExp(`body\\[data-pane="${pane}"\\] \\.content > \\[data-pane="${pane}"\\]`),
      `missing display rule for pane ${pane}`,
    );
  }
});

test("the HTML loads i18n first and every bound static key exists", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const catalogScript = html.indexOf('<script src="i18n-catalog.js"></script>');
  const moduleScript = html.indexOf('<script src="i18n.js"></script>');
  const liveSettingsScript = html.indexOf('<script src="live-provider-settings.js"></script>');
  const appScript = html.indexOf('<script src="app.js"></script>');
  assert.ok(
    catalogScript >= 0 &&
      moduleScript > catalogScript &&
      liveSettingsScript > moduleScript &&
      appScript > liveSettingsScript,
  );

  const keys = new Set();
  for (const match of html.matchAll(/\bdata-i18n="([^"]+)"/g)) keys.add(match[1]);
  for (const match of html.matchAll(/\bdata-i18n-attr="([^"]+)"/g)) {
    for (const binding of i18n.parseAttributeBindings(match[1])) keys.add(binding.key);
  }
  assert.ok(keys.size > 60, "expected broad static coverage");
  for (const key of keys) {
    assert.ok(catalog.languages["zh-CN"][key], `missing Chinese HTML key ${key}`);
    assert.ok(catalog.languages["en-US"][key], `missing English HTML key ${key}`);
  }
});

test("planning model keys are password fields and only the selected model is handed to the brain", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const rust = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const runtime = fs.readFileSync(path.join(__dirname, "..", "src", "runtime.rs"), "utf8");
  for (const provider of ["openrouter", "openai", "anthropic", "gemini", "deepseek"]) {
    const input =
      html.match(new RegExp(`<input\\b[^>]*\\bid="planning-key-${provider}"[^>]*>`, "s"))?.[0] ?? "";
    assert.ok(input, `missing planning password field for ${provider}`);
    assert.match(input, /\btype="password"/);
    assert.match(input, /\bautocomplete="off"/);
    assert.doesNotMatch(input, /\bvalue\s*=/i, "planning key fields must never be pre-filled");
    assert.match(html, new RegExp(`id="planning-key-save-${provider}"`));
    assert.match(html, new RegExp(`id="planning-key-clear-${provider}"`));
  }
  assert.match(app, /invoke\("save_model_settings",\s*\{\s*provider,\s*model\s*\}\)/);
  assert.match(app, /invoke\("save_model_key",\s*\{\s*provider,\s*apiKey\s*\}\)/);
  assert.match(app, /invoke\("clear_model_key",\s*\{\s*provider\s*\}\)/);
  assert.match(app, /planningModelStatus = await invoke\("save_model_key"[\s\S]{0,120}view\.input\.value = ""/);
  assert.match(rust, /state\.model_settings\.selected\(\)[\s\S]{0,180}model_credentials::runtime_environment\(choice\.provider\)/);
});

test("planner readiness uses loopback discovery and exposes a direct recovery action without secrets", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const rust = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  assert.match(html, /<option value="demo"[^>]*data-i18n="planningModel\.provider\.demo"/);
  assert.match(html, /id="planning-readiness-check"/);
  assert.match(html, /id="planning-readiness-action"/);
  assert.match(html, /id="planning-ollama-model-list"/);
  assert.match(app, /invoke\("model_readiness_check",\s*\{\s*provider,\s*model\s*\}\)/);
  assert.doesNotMatch(app, /model_readiness_check[\s\S]{0,120}apiKey/);
  assert.match(app, /action === "configure_key"[\s\S]{0,120}\.input\.focus\(\)/);
  assert.match(app, /action === "select_vision_model"[\s\S]{0,180}savePlanningModel\(\)/);
  assert.match(app, /provider === "demo"\s*\?\s*"demo"\s*:\s*planningDraft\.model/);
  assert.match(rust, /async fn model_readiness_check/);
  assert.match(rust, /spawn_blocking[\s\S]{0,220}discover_ollama/);
  assert.match(rust, /effective_planner_mode\(planner,\s*&settings\.mode\)/);
  assert.match(rust, /Demo is offline and cannot start Live/);
  assert.match(rust, /model_readiness_check,\s*\n\s*register|model_readiness_check,[\s\S]{0,180}save_model_settings/);
});

test("Magpie becomes the visible planning choice and triggers one managed brain restart", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const rust = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const catalog = fs.readFileSync(path.join(__dirname, "i18n-catalog.js"), "utf8");
  assert.match(html, /<option value="magpie" hidden data-i18n="planningModel\.provider\.magpie"/);
  assert.match(rust, /configure_magpie\([\s\S]{0,300}model_settings[\s\S]{0,120}\.select\(ModelProvider::Magpie\.as_str\(\)/);
  assert.match(rust, /configure_magpie[\s\S]{0,700}restart_brain_for_runtime_settings\(&state\)/);
  assert.match(rust, /configured\.restart_required = !applied/);
  assert.match(rust, /ModelProvider::Magpie => recipients\.push\("planner:magpie"/);
  assert.match(rust, /migrate_saved_magpie_selection[\s\S]{0,240}model_service::saved_selection\(\)/);
  assert.match(app, /"planner:magpie": "disclosure\.recipient\.planner\.magpie"/);
  assert.match(app, /restarted: result\.restart_required === false/);
  assert.match(app, /await refreshPlanningModelSettings\(true\)/);
  assert.match(catalog, /"models\.configured": "已应用 \{model\}，本机 brain 已重启"/);
  assert.match(catalog, /"models\.configuredPendingRestart"/);
});

test("a pasted planner key is checked before save and a refusal does not replace the stored key", () => {
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const catalog = fs.readFileSync(path.join(__dirname, "i18n-catalog.js"), "utf8");
  const rust = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  assert.match(
    app,
    /invoke\("verify_model_key",\s*\{\s*provider,\s*apiKey\s*\}\)[\s\S]{0,260}verdict === "refused"[\s\S]{0,260}return;[\s\S]{0,260}invoke\("save_model_key"/,
  );
  assert.match(app, /planningModel\.key\.limited/);
  assert.match(app, /planningModel\.key\.unverified/);
  assert.match(catalog, /"planningModel\.key\.refused"/);
  assert.match(rust, /async fn verify_model_key/);
  assert.match(rust, /key_verification::verify\(provider,\s*&api_key\)/);
  assert.match(rust, /verify_model_key,[\s\S]{0,180}clear_model_key/);
  assert.doesNotMatch(rust, /log\([^\n]*api_key/);
});

test("Live provider controls expose three empty password fields and keys stay out of browser storage and rendered text", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const select = html.match(/<select\b[^>]*\bid="live-provider-select"[^>]*>[\s\S]*?<\/select>/)?.[0] ?? "";
  assert.ok(select, "Live provider selector must exist");
  for (const provider of liveSettings.PROVIDERS) {
    assert.match(select, new RegExp(`<option\\s+value="${provider}"`));
  }
  const optionValues = [...select.matchAll(/<option\b[^>]*\bvalue="([^"]+)"/g)].map((match) => match[1]);
  assert.deepEqual(optionValues, [...liveSettings.PROVIDERS]);

  for (const id of ["gemini", "openai", "qwen"]) {
    const input =
      html.match(new RegExp(`<input\\b[^>]*\\bid="live-key-${id}"[^>]*>`, "s"))?.[0] ?? "";
    assert.ok(input, `missing password field for ${id}`);
    assert.match(input, /\btype="password"/);
    assert.match(input, /\bautocomplete="off"/);
    assert.doesNotMatch(input, /\bvalue\s*=/i, "key fields must never be pre-filled");
    assert.match(html, new RegExp(`id="live-key-save-${id}"`));
    assert.match(html, new RegExp(`id="live-key-clear-${id}"`));
  }
  for (const provider of liveSettings.PROVIDERS) {
    assert.match(html, new RegExp(`data-live-provider="${provider}"`));
  }

  assert.match(app, /invoke\("save_live_key",\s*\{\s*provider,\s*apiKey\s*\}\)/);
  assert.match(app, /invoke\("clear_live_key",\s*\{\s*provider\s*\}\)/);
  assert.match(app, /invoke\("live_key_status"\)/);
  assert.match(app, /invoke\("live_provider_get"\)/);
  assert.match(app, /invoke\("select_live_provider",\s*\{\s*provider:\s*requested\s*\}\)/);
  assert.doesNotMatch(app, /invoke\("(?:save|clear)_gemini_key"/);
  assert.doesNotMatch(
    app,
    /(?:localStorage\.setItem|sessionStorage\.setItem|textContent\s*=|innerHTML\s*=)[^;\n]*(?:apiKey|liveProvider)/i,
    "Live keys and provider state must not be persisted by browser storage or written into rendered text",
  );
});

test("Live key slots are independent while only one provider can be selected", () => {
  assert.deepEqual([...liveSettings.PROVIDERS], [
    "gemini_live",
    "openai_realtime",
    "qwen_omni",
  ]);
  const initial = liveSettings.normalizeStatuses({
    gemini: false,
    openai: true,
    qwen: false,
  });
  const geminiSaved = liveSettings.updateKeyConfigured(initial, "gemini_live", true);
  assert.deepEqual(geminiSaved, {
    gemini_live: true,
    openai_realtime: true,
    qwen_omni: false,
  });
  const allSaved = liveSettings.updateKeyConfigured(geminiSaved, "qwen_omni", true);
  assert.deepEqual(allSaved, {
    gemini_live: true,
    openai_realtime: true,
    qwen_omni: true,
  });
  const openaiCleared = liveSettings.updateKeyConfigured(allSaved, "openai_realtime", false);
  assert.deepEqual(openaiCleared, {
    gemini_live: true,
    openai_realtime: false,
    qwen_omni: true,
  });

  assert.deepEqual(
    liveSettings.PROVIDERS.map((provider) => liveSettings.normalizeProvider(provider)),
    [...liveSettings.PROVIDERS],
  );
  assert.equal(liveSettings.normalizeProvider("openai-realtime"), "openai_realtime");
  assert.equal(liveSettings.normalizeProvider("gemini_live,openai_realtime"), null);
});

test("Live has one overlay switch on Home and mode changes reconnect without replacing the mode", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const mode = html.match(/<select\b[^>]*\bid="session-mode"[^>]*>/)?.[0] ?? "";
  const overlay = html.match(/<input\b[^>]*\bid="live-overlay-toggle"[^>]*>/)?.[0] ?? "";
  const liveCard = html.match(/<section\b[^>]*\bid="live-card"[^>]*>[\s\S]*?<\/section>/)?.[0] ?? "";

  assert.ok(mode, "the base work-mode selector must remain separate");
  assert.ok(overlay, "the home page needs a Live overlay switch");
  assert.match(overlay, /\btype="checkbox"/);
  assert.match(overlay, /\brole="switch"/);
  assert.doesNotMatch(html, /data-pane="live"/, "Live is not a top-level work mode or navigation pane");
  assert.doesNotMatch(html, /\bid="live-start"/, "there must be no second Live switch");
  assert.match(liveCard, /data-pane="home"/);
  assert.match(liveCard, /id="live-details"/);
  assert.match(liveCard, /id="live-consent"/);
  assert.match(liveCard, /id="live-stop"/);

  assert.match(app, /buttons\.sessionMode\.addEventListener\("change",\s*\(\)\s*=>\s*changeSessionMode\(\)\)/);
  assert.match(app, /if \(liveDesired\) byId\("live-details"\)\.open = true/);
  assert.match(app, /paneMeta\[savedPane\] \? savedPane : "home"/);
  assert.match(app, /async function changeSessionMode\(\)[\s\S]*?connectFromControls\(\)/);
  assert.match(
    app,
    /requestedMode === "drive" && !snapshot\.driveConsented[\s\S]*?render\(snapshot\);[\s\S]*?return;/,
    "Drive must preserve the requested mode while persistent permissions are still off",
  );
  assert.match(
    app,
    /const needsDrive = buttons\.sessionMode\.value === "drive" && !next\.driveConsented/,
    "Home must explain when Drive still needs persistent permission",
  );
  assert.match(app, /home\.permissions\.driveNeeded/);
  assert.match(app, /buttons\.homePermissionsOpen\.addEventListener\("click",[\s\S]*?activatePane\("permissions"\)/);
  assert.doesNotMatch(html, /id="drive-consent-card"/);
  assert.match(app, /async function setLiveEnabled\(enabled\)[\s\S]*?if \(enabled\)[\s\S]*?connectFromControls\(\)[\s\S]*?invoke\("live_start"\)/);
  assert.doesNotMatch(app, /buttons\.liveStart/);
});

test("work modes show the effective session and Drive revocation stops the active session", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const rust = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const runtime = fs.readFileSync(path.join(__dirname, "..", "src", "runtime.rs"), "utf8");
  const session = fs.readFileSync(path.join(__dirname, "..", "src", "session.rs"), "utf8");
  const functionBody = (source, name) =>
    source.match(new RegExp(`fn ${name}[\\s\\S]*?\\n}\\n`))?.[0] ?? "";

  assert.match(runtime, /pub session_mode: String/);
  assert.match(runtime, /pub fn session_status_with_mode[\s\S]{0,320}mode: Some\(mode\.into\(\)\)/);
  assert.match(
    functionBody(rust, "connect_requested"),
    /apply_effective_planner_mode\(planner,\s*settings\)/,
  );
  const restart = functionBody(rust, "restart_brain_for_runtime_settings");
  assert.match(restart, /sync_saved_connection_mode\(state, planner, snapshot\.drive_consented\)/);
  assert.match(restart, /reconnect_if_mode_changed\(state, &snapshot, connection\)/);
  assert.match(restart, /planner != Some\(ModelProvider::Demo\)/);
  const normalized = functionBody(rust, "normalized_connection_mode");
  assert.match(normalized, /effective_planner_mode\(planner, &connection\.mode\)/);
  assert.match(normalized, /mode == "drive" && !drive_consented/);
  assert.match(normalized, /mode == "background" && connection\.private\.is_none\(\)/);
  const connect = functionBody(rust, "connect_session");
  assert.match(connect, /-> Result<AppSnapshot, String>/);
  assert.match(connect, /let mode = effective_planner_mode\(planner,\s*&mode\)/);
  assert.match(connect, /state\.controller\.snapshot\(\)/);
  const denyDrive = functionBody(rust, "deny_drive_consent");
  assert.match(denyDrive, /state\.session\.revoke_drive\(\)[\s\S]{0,180}state\.controller\.deny_drive_consent\(\)/);

  assert.match(session, /RevokeDrive\s*\{[\s\S]{0,80}reply/);
  assert.match(session, /pub fn revoke_drive\(&self\)[\s\S]{0,520}SessionCommand::RevokeDrive/);
  assert.match(session, /fn revoke_drive\(&mut self\)[\s\S]{0,800}host\.stop\(\)[\s\S]{0,260}self\.disconnect_inner\(false\)/);
  assert.match(session, /session_status_with_mode\(true,\s*mode\.as_str\(\), None\)/);
  assert.match(session, /session_status_with_mode\(false,\s*Mode::DryRun\.as_str\(\), None\)/);

  assert.match(app, /function syncAppliedSessionMode\(next\)[\s\S]{0,260}next\.sessionMode/);
  assert.match(
    app,
    /let requestedSessionMode = null;[\s\S]*?function syncAppliedSessionMode\(next\)[\s\S]*?!requestedSessionMode \|\| requestedSessionMode === next\.sessionMode/,
    "a pending Drive selection must survive snapshots until consent is handled",
  );
  assert.match(
    app,
    /requestedMode === "drive" && !snapshot\.driveConsented[\s\S]*?render\(snapshot\);[\s\S]*?return;/,
    "the requested Drive mode must remain pending while the active session is still dry-run",
  );
  assert.match(app, /const applied = await invoke\("connect_session", settings\)/);
  assert.match(app, /const effectiveMode = applied\?\.sessionMode \?\? settings\.mode/);
  assert.match(app, /requestedSessionMode = null;[\s\S]{0,100}buttons\.sessionMode\.value = appliedSessionMode/);
  assert.match(app, /buttons\.sessionMode\.value = appliedSessionMode/);
  assert.match(
    app,
    /requestedMode === "drive" && !snapshot\.driveConsented[\s\S]{0,220}planningModelStatus\?\.provider !== "demo"/,
  );
  assert.match(
    app,
    /byId\("private-target"\)\.addEventListener\("change",[\s\S]{0,180}changeSessionMode\(\)/,
  );
  assert.doesNotMatch(html, /id="drive-consent-card"/);
  assert.doesNotMatch(app, /buttons\.driveRequest|buttons\.driveApprove|buttons\.driveDeny/);
  assert.match(app, /home\.permissions\.driveNeeded/);

  assert.match(html, /id="private-target"[\s\S]{0,280}data-i18n="home\.connect\.targetHint"/);
  assert.match(catalog.languages["zh-CN"]["home.connect.targetHint"], /所有模式/);
  assert.match(catalog.languages["en-US"]["home.connect.targetHint"], /all modes/);
  assert.match(rust, /ModelProvider::Demo => recipients\.push\("planner:demo"\.into\(\)\)/);
  assert.match(app, /"planner:demo": "disclosure\.recipient\.planner\.demo"/);
  assert.ok(catalog.languages["zh-CN"]["disclosure.recipient.planner.demo"]);
  assert.ok(catalog.languages["en-US"]["disclosure.recipient.planner.demo"]);
});

test("Home exposes a visible stop control, transient answer actions, and recent tasks", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const rust = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const runtime = fs.readFileSync(path.join(__dirname, "..", "src", "runtime.rs"), "utf8");
  for (const id of [
    "current-work-card",
    "home-stop",
    "current-answer-card",
    "answer-dismiss",
    "answer-copy",
    "answer-insert",
    "answer-insert-app",
    "session-recovery",
    "session-recovery-system",
    "session-recovery-reconnect",
    "recent-card",
    "recent-see-all",
  ]) {
    assert.match(html, new RegExp(`id="${id}"`), `missing Home control ${id}`);
  }
  assert.match(app, /invoke\("stop_task"\)/);
  assert.match(app, /invoke\("dismiss_current_answer"\)/);
  assert.match(app, /navigator\.clipboard\.writeText\(answer\)/);
  assert.match(app, /input\.value = answer/);
  assert.match(app, /invoke\("insert_current_answer"\)/);
  assert.match(app, /next\.answerInsert === "inserting"/);
  assert.match(app, /sessionRecovery\.hidden = !\(next\.consented && !next\.connected && Boolean\(next\.sessionError\)\)/);
  assert.match(app, /sessionRecoverySystem\.addEventListener\("click",[\s\S]*?activatePane\("system"\)[\s\S]*?capability-readiness-card[\s\S]*?scrollIntoView/);
  assert.match(app, /sessionRecoveryReconnect\.addEventListener\("click",[\s\S]*?buttons\.sessionConnect\.click\(\)/);
  assert.match(
    app,
    /renderedConfirmId !== confirmation\.id[\s\S]{0,120}confirmCard\.scrollIntoView\(\{ block: "center" \}\)/,
    "a new safety confirmation must be scrolled into view before the user can approve it",
  );
  assert.match(app, /activatePane\("history"\)/);
  assert.match(
    runtime,
    /RuntimeCommand::SpeechSay \{ text, reply \}[\s\S]{0,400}current_answer[\s\S]{0,300}runtime\.speech_say\(&text\)/,
  );
  assert.match(
    rust,
    /fn stop_active_work[\s\S]{0,260}live_stop\(\)[\s\S]{0,160}cancel_work\(\)[\s\S]{0,100}session\.stop\(\)/,
  );
  assert.match(rust, /fn stop_task[\s\S]{0,180}stop_active_work\(&state\.controller, &state\.session\)/);
  assert.match(
    rust,
    /fn insert_current_answer[\s\S]{0,1800}answer_insert_state\(runtime::AnswerInsertUi::Inserting\)[\s\S]{0,500}window\.hide\(\)[\s\S]{0,800}session\.insert_answer\(text\)/,
  );
});

test("shortcut settings expose persistent talk, stop, and open bindings with a fixed Esc Esc stop", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const rust = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const runtime = fs.readFileSync(path.join(__dirname, "..", "src", "runtime.rs"), "utf8");
  for (const id of [
    "shortcut-talk",
    "shortcut-stop",
    "shortcut-open",
    "shortcut-save",
    "shortcut-reset",
    "shortcut-result",
  ]) {
    assert.match(html, new RegExp(`id="${id}"`), `missing shortcut control ${id}`);
  }
  assert.match(app, /invoke\("shortcut_settings_get"\)/);
  assert.match(app, /invoke\("save_shortcut_settings",\s*\{\s*settings\s*\}\)/);
  assert.match(app, /next\.commandBoxRequests > handledCommandBoxRequest/);
  assert.match(app, /input\.focus\(\)/);
  assert.match(rust, /check_registration\(&settings, &previous\)/);
  assert.match(rust, /controller\.open_command_box\(\)/);
  assert.match(runtime, /HostEvent::Stopped[\s\S]{0,220}stop_speech\(\)/);
});

test("recipient disclosure is visible and changes invalidate the previous approval", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const rust = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  assert.match(html, /id="disclosure-recipients"/);
  assert.match(html, /id="disclosure-status"/);
  assert.match(app, /next\.disclosureRecipients/);
  assert.match(app, /home\.consent\.recipientsChanged/);
  assert.match(rust, /fn current_disclosure_recipients/);
  assert.match(rust, /fn refresh_data_disclosure/);
  assert.match(rust, /consent_store::covers\(&accepted, &recipients\)/);
  assert.match(rust, /fn live_start[\s\S]{0,900}refresh_data_disclosure\(&state, true\)/);
});

test("first-run onboarding preserves progress and gates approval and local capabilities", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const rust = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  for (const id of [
    "onboarding",
    "onboarding-consent-allow",
    "onboarding-consent-deny",
    "onboarding-recheck",
    "onboarding-next",
    "onboarding-finish",
    "onboarding-run",
  ]) {
    assert.match(html, new RegExp(`id="${id}"`), `missing onboarding control ${id}`);
  }
  for (const command of [
    "onboarding_get",
    "onboarding_update",
    "onboarding_complete",
    "onboarding_reset",
  ]) {
    assert.match(app, new RegExp(`invoke\\("${command}"`));
    assert.match(rust, new RegExp(`fn ${command.replace("onboarding_", "onboarding_")}`));
  }
  assert.match(
    app,
    /async function allowOnboardingDisclosure[\s\S]{0,900}invoke\("request_consent"\)[\s\S]{0,180}invoke\("approve_consent"\)/,
  );
  assert.match(
    app,
    /onboardingUi\.next\.disabled\s*=\s*busy \|\|[\s\S]{0,240}onboardingApproved\(snapshot\)[\s\S]{0,180}onboardingPermissionsReady\(snapshot\)/,
  );
  assert.match(app, /await refreshOnboarding\(true\)/);
  assert.match(
    rust,
    /fn approve_consent[\s\S]{0,760}refresh_data_disclosure\(&state, false\)/,
  );
});

test("microphone preferences persist a stable endpoint and expose fallback without browser storage", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const main = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const runtime = fs.readFileSync(path.join(__dirname, "..", "src", "runtime.rs"), "utf8");
  for (const id of [
    "microphone-select",
    "microphone-refresh",
    "microphone-effective",
    "microphone-result",
  ]) {
    assert.match(html, new RegExp(`id="${id}"`), `missing microphone control ${id}`);
  }
  assert.match(app, /invoke\("microphone_settings_get"\)/);
  assert.match(app, /invoke\("save_microphone_selection",\s*\{\s*deviceId:/);
  assert.match(app, /microphone\.effective\.fallback/);
  assert.doesNotMatch(
    app,
    /(?:localStorage\.setItem|sessionStorage\.setItem)[^;\n]*microphone/i,
  );
  assert.match(main, /fn save_microphone_selection[\s\S]{0,700}state\.controller\.select_microphone/);
  assert.match(runtime, /RuntimeCommand::SelectMicrophone[\s\S]{0,300}audio\.select_microphone/);
});

test("persistent permission settings cover screen, microphone, drive, and Live", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const main = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const runtime = fs.readFileSync(path.join(__dirname, "..", "src", "runtime.rs"), "utf8");
  const store = fs.readFileSync(path.join(__dirname, "..", "src", "permissions_store.rs"), "utf8");
  for (const id of [
    "permission-screen",
    "permission-microphone",
    "permission-drive",
    "permission-live",
    "permissions-save",
    "permissions-status",
  ]) {
    assert.match(html, new RegExp(`id="${id}"`), `missing permission control ${id}`);
  }
  assert.match(html, /data-pane="permissions"/);
  assert.match(app, /invoke\("save_permissions",\s*\{\s*settings:/);
  assert.match(app, /renderPermissions\(next\)/);
  assert.match(main, /fn permissions_get/);
  assert.match(main, /fn save_permissions/);
  assert.match(main, /permissions_store::load\(&state\.permissions_path\)/);
  assert.match(main, /stop_permissions_if_running\(&state\)/);
  assert.match(runtime, /RuntimeCommand::SetPermissions/);
  assert.match(store, /version: u32/);
  assert.match(store, /permissions_round_trip_and_default_when_missing/);
});

test("Home shows one permission summary while recipient confirmation stays conditional", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const styles = fs.readFileSync(path.join(__dirname, "styles.css"), "utf8");
  for (const id of [
    "home-permissions-card",
    "home-permissions-open",
    "home-permission-screen",
    "home-permission-microphone",
    "home-permission-drive",
    "home-permission-live",
    "home-permissions-hint",
    "home-disclosure-card",
  ]) {
    assert.match(html, new RegExp(`id="${id}"`), `missing Home permission element ${id}`);
  }
  assert.doesNotMatch(html, /id="request"/);
  assert.doesNotMatch(html, /id="drive-consent-card"/);
  assert.match(html, /id="home-disclosure-card"[^>]*hidden/);
  assert.match(app, /byId\("home-disclosure-card"\)\.hidden = !next\.consentRequired/);
  assert.match(
    app,
    /buttons\.homePermissionsOpen\.addEventListener\("click",[\s\S]{0,220}activatePane\("permissions"\)/,
  );
  assert.match(app, /home\.permissions\.driveNeeded/);
  assert.match(
    app,
    /const needsDisclosure = message\.includes\("confirm the current data recipients"\);[\s\S]{0,520}render\(await invoke\("request_consent"\)\);/,
    "a blocked save must create the minimal recipient confirmation request",
  );
  assert.match(styles, /\.home-permissions-card \.permission-summary/);
});

test("permission checkboxes keep an editable draft instead of snapping back to the snapshot", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const styles = fs.readFileSync(path.join(__dirname, "styles.css"), "utf8");
  const changeHandler =
    app.match(/input\.addEventListener\("change", \(event\) => \{[\s\S]*?\n  \}\);/)?.[0] ?? "";
  assert.ok(changeHandler, "permission change handler must exist");
  assert.match(changeHandler, /permissionsDraft\[draftKey\] = event\.currentTarget\.checked;/);
  assert.match(changeHandler, /renderPermissionsStatus\(snapshot\);/);
  assert.doesNotMatch(
    changeHandler,
    /renderPermissions\(snapshot\)/,
    "re-rendering checked state from the old snapshot makes the checkbox appear unclickable",
  );
  assert.match(app, /if \(!permissionsDraft\) permissionsDraft = permissionDraftFrom\(next\);/);
  assert.match(app, /permissionsDraft = null;[\s\S]{0,160}render\(result\);/);
  assert.match(html, /id="permission-screen"[^>]*type="checkbox"|type="checkbox"[^>]*id="permission-screen"/);
  assert.match(styles, /\.permission-toggle input:checked::after/);
});

test("automatic brain start is configurable without passing keys to external services", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const main = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  assert.match(html, /id="brain-auto-start"/);
  assert.match(app, /invoke\("brain_settings_get"\)/);
  assert.match(app, /invoke\("save_brain_settings",\s*\{\s*settings:\s*\{\s*autoStart:/);
  assert.match(
    main,
    /let ensured = if state\.brain_settings\.current\(\)\.auto_start[\s\S]{0,420}owner_token:\s*None/,
  );
  assert.match(
    main,
    /if !auto_start \{[\s\S]{0,700}brain_restart_skipped[\s\S]{0,300}return Ok\(false\)/,
  );
});

test("system status restarts only a brain started and managed by Freefall", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const styles = fs.readFileSync(path.join(__dirname, "styles.css"), "utf8");
  const catalog = fs.readFileSync(path.join(__dirname, "i18n-catalog.js"), "utf8");
  const main = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const service = fs.readFileSync(path.join(__dirname, "..", "src", "brain_service.rs"), "utf8");
  assert.match(
    html,
    /id="brain-auto-start"[\s\S]{0,900}id="brain-runtime-panel"[\s\S]{0,900}id="brain-restart"/,
  );
  assert.equal((html.match(/id="brain-restart"/g) ?? []).length, 1);
  assert.match(styles, /\.brain-runtime\s*\{[\s\S]{0,500}grid-column:\s*1\s*\/\s*-1/);
  assert.match(app, /invoke\("brain_runtime_status_get"\)/);
  assert.match(app, /invoke\("restart_local_brain"\)/);
  assert.match(
    app,
    /!brainRuntimeStatus\.canRestart\s*\|\|\s*!brainAutoStart/,
  );
  assert.match(main, /fn restart_local_brain[\s\S]{0,700}!before\.can_restart/);
  assert.match(
    main,
    /fn restart_local_brain[\s\S]{0,1200}restart_brain_for_runtime_settings\(&state\)/,
  );
  assert.match(main, /brain_runtime_status_get,\s*\n\s*restart_local_brain,/);
  assert.match(
    service,
    /Listener::Freefall => BrainRuntimeStatus::running\(BrainRuntimeState::Reused, false\)/,
  );
  assert.match(service, /running\(BrainRuntimeState::Managed, true\)/);
  assert.match(service, /running: None,[\s\S]{0,80}can_restart: false/);
  assert.match(catalog, /"brainRestart\.autoStartOff"/);
  assert.match(catalog, /"brainRestart\.state\.managed"/);
});

test("memory and per-app notes stay local by default and are wired into sessions", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const main = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const session = fs.readFileSync(path.join(__dirname, "..", "src", "session.rs"), "utf8");
  const core = fs.readFileSync(path.join(__dirname, "..", "..", "core", "src", "session.rs"), "utf8");
  assert.match(html, /id="memory-enabled"/);
  assert.match(html, /id="app-notes-enabled"/);
  assert.match(html, /id="app-note-text"[^>]*maxlength="200"/);
  assert.match(app, /invoke\("save_content_settings"/);
  assert.match(app, /invoke\("memory_clear"\)/);
  assert.match(app, /invoke\("app_notes_add",\s*\{\s*app,\s*note\s*\}\)/);
  assert.doesNotMatch(app, /localStorage\.setItem\([^\n]*(?:memory|app.?notes)/i);
  assert.match(main, /fn save_content_settings[\s\S]{0,900}state\.content_settings\.save/);
  assert.match(session, /TaskOrigin::User[\s\S]{0,500}memory\.record/);
  assert.match(session, /options\.app_notes = self\.content_settings\.current\(\)\.app_notes_enabled/);
  assert.match(core, /app_notes: Some\(self\.cfg\.app_notes\)/);
  assert.match(core, /pub fn set_memory[\s\S]{0,180}MEMORY_SET/);
});

test("safety settings persist a bounded countdown and fail closed on timeout", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const main = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const session = fs.readFileSync(path.join(__dirname, "..", "src", "session.rs"), "utf8");
  const core = fs.readFileSync(path.join(__dirname, "..", "..", "core", "src", "session.rs"), "utf8");
  assert.match(html, /id="safety-confirm-risky"/);
  assert.match(html, /id="safety-countdown"[^>]*min="1"[^>]*max="10"/);
  assert.match(app, /invoke\("save_safety_settings"/);
  assert.match(main, /fn save_safety_settings[\s\S]{0,900}state\.safety_settings\.save/);
  assert.match(session, /options\.confirmations = safety\.confirm_risky/);
  assert.match(session, /options\.confirm_countdown = f64::from\(safety\.countdown_s\)/);
  assert.match(core, /set_confirm_countdown[\s\S]{0,300}clamp\(1\.0, 10\.0\)/);
  assert.match(core, /deny_pending_confirmation\("confirmation timed out"\)/);
  assert.match(core, /approved: false/);
});

test("diagnostic copy is an explicit UI action over a bounded, detail-free report", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const main = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const report = fs.readFileSync(
    path.join(__dirname, "..", "src", "diagnostic_report.rs"),
    "utf8",
  );
  assert.match(html, /id="about-version"/);
  assert.match(html, /id="diagnostic-copy"/);
  assert.match(app, /invoke\("app_version"\)/);
  assert.match(app, /invoke\("diagnostic_report_copy"\)/);
  assert.match(app, /diagnosticNotice = \{ tone: "bad", key: "about\.copyFailed" \}/);
  assert.match(main, /fn diagnostic_report_copy[\s\S]{0,400}set_clipboard_text/);
  assert.match(report, /const EVENTS: &\[&str\]/);
  assert.match(report, /let Some\(\(timestamp, event, _detail\)\)/);
  assert.doesNotMatch(report, /PREFIXES\.iter/);
  assert.match(report, /SENTINEL-allowed-event-detail/);
});

test("privacy status exposes the effective capture source without offering unsafe password toggles", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const main = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const policy = fs.readFileSync(
    path.join(__dirname, "..", "src", "privacy_policy.rs"),
    "utf8",
  );
  assert.match(html, /id="privacy-card"/);
  assert.match(html, /id="privacy-scope"/);
  assert.match(html, /id="privacy-overlay"/);
  assert.match(html, /id="privacy-passwords"/);
  assert.doesNotMatch(html, /id="[^"]*password[^"]*"\s+type="checkbox"/i);
  assert.match(app, /invoke\("privacy_capture_policy"\)/);
  assert.match(main, /privacy_capture_policy[\s\S]{0,600}PrivacyCapturePolicy::inspect/);
  assert.match(policy, /capture_scope != CaptureScope::SingleApp/);
  assert.match(policy, /password_manager_protection: true/);
});

test("Windows capability readiness shows bounded states and direct recovery paths", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const rust = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const module = fs.readFileSync(
    path.join(__dirname, "..", "src", "capability_readiness.rs"),
    "utf8",
  );
  assert.match(html, /id="capability-readiness-card"/);
  assert.match(html, /id="capability-list"/);
  assert.match(html, /id="onboarding-capability-list"/);
  assert.match(html, /id="capability-recheck"/);
  assert.match(app, /invoke\("capability_readiness_get"\)/);
  assert.match(app, /invoke\("open_sound_settings"\)/);
  assert.match(app, /const capabilityIds = \["capture", "microphone", "speaker", "input", "passwordMask"\]/);
  assert.match(app, /check\.id === "microphone" \? "voice" : check\.id === "speaker" \? "sound" : "recheck"/);
  assert.match(app, /activatePane\("voice"\)[\s\S]{0,260}microphoneSelect\.focus\(\)/);
  assert.match(app, /step === "permissions"[\s\S]{0,180}refreshCapabilityReadiness\(\)/);
  assert.match(app, /await refreshCapabilityReadiness\(true\)/);
  assert.match(rust, /fn capability_readiness_get\(\)[\s\S]{0,180}capability_readiness::inspect\(\)/);
  assert.match(rust, /mode == "drive"[\s\S]{0,260}drive_block_reason/);
  assert.match(module, /pub enum CapabilityState[\s\S]{0,120}Ready[\s\S]{0,120}NeedsAttention[\s\S]{0,120}Unavailable/);
  for (const id of ["capture", "microphone", "speaker", "input", "passwordMask"]) {
    assert.ok(catalog.languages["zh-CN"][`capabilities.item.${id}`]);
    assert.ok(catalog.languages["en-US"][`capabilities.item.${id}`]);
  }
  assert.match(catalog.languages["zh-CN"]["capabilities.body"], /不会截取画面/);
  assert.match(catalog.languages["en-US"]["capabilities.body"], /neither capture pixels nor open audio streams/);
});

test("Windows login startup is current-user only and separate from brain or screen sharing", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const main = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const startup = fs.readFileSync(
    path.join(__dirname, "..", "src", "startup_registration.rs"),
    "utf8",
  );
  assert.match(html, /id="startup-registration-enabled"/);
  assert.match(app, /invoke\("startup_registration_get"\)/);
  assert.match(app, /invoke\("set_startup_registration",\s*\{\s*enabled\s*\}\)/);
  assert.match(
    catalog.languages["en-US"]["startupRegistration.body"],
    /does not by itself start/i,
  );
  assert.match(main, /fn set_startup_registration[\s\S]{0,240}startup_registration::set_enabled/);
  assert.match(startup, /HKEY_CURRENT_USER/);
  assert.match(startup, /CurrentVersion\\Run/);
  assert.match(startup, /--startup/);
  assert.doesNotMatch(startup, /HKEY_LOCAL_MACHINE|RunServices|ScheduledTask/);
});

test("the tray exposes live status, unified stop, and direct navigation without task content", () => {
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const main = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const presence = fs.readFileSync(
    path.join(__dirname, "..", "src", "tray_presence.rs"),
    "utf8",
  );
  assert.match(main, /MenuItem::with_id\(app, "stop"/);
  assert.match(main, /MenuItem::with_id\(app, "history"/);
  assert.match(main, /MenuItem::with_id\(app, "models"/);
  assert.match(main, /MenuItem::with_id\(app, "system"/);
  assert.match(main, /stop_active_work\(&state\.controller, &state\.session\)/);
  assert.match(main, /set_tooltip\(Some\(presence\.tooltip\(chinese\)\)\)/);
  assert.match(app, /subscribeTauriEvent\("freefall-navigate"/);
  assert.match(app, /if \(paneMeta\[event\.payload\]\) activatePane\(event\.payload\)/);
  assert.match(presence, /pending_confirmation[\s\S]{0,400}live_active/);
  assert.doesNotMatch(presence, /title|transcript|task_text/);
});

test("expand and collapse labels are localized DOM text instead of CSS copy", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const styles = fs.readFileSync(path.join(__dirname, "styles.css"), "utf8");
  assert.match(html, /class="details-expand" data-i18n="common\.expand"/);
  assert.match(html, /class="details-collapse" data-i18n="common\.collapse"/);
  assert.doesNotMatch(
    styles,
    /content:\s*["'][^"']*[\p{Script=Han}][^"']*["']/u,
    "localized Chinese copy must not be fixed in CSS content",
  );
});

test("language tags normalize to the supported regional locales", () => {
  assert.equal(i18n.normalizeLanguage("zh"), "zh-CN");
  assert.equal(i18n.normalizeLanguage("zh-Hans-CN"), "zh-CN");
  assert.equal(i18n.normalizeLanguage("zh_TW"), "zh-CN");
  assert.equal(i18n.normalizeLanguage("en"), "en-US");
  assert.equal(i18n.normalizeLanguage("en-GB"), "en-US");
  assert.equal(i18n.normalizeLanguage("fr-FR"), null);
  assert.equal(i18n.normalizeMode("EN_us"), "en-US");
  assert.equal(i18n.normalizeMode("system"), "system");
  assert.equal(i18n.normalizeMode("fr-FR"), "zh-CN");
});

test("system mode follows the first supported browser language and otherwise uses Chinese", () => {
  assert.equal(i18n.resolveLanguage("system", ["fr-FR", "en-GB", "zh-CN"]), "en-US");
  assert.equal(i18n.resolveLanguage("system", ["zh-Hant-TW", "en-US"]), "zh-CN");
  assert.equal(i18n.resolveLanguage("system", ["de-DE"]), "zh-CN");
  assert.equal(i18n.resolveLanguage("en-US", ["zh-CN"]), "en-US");
});

test("translation interpolates values, falls back to Chinese, and reports missing keys", () => {
  const missing = [];
  const instance = i18n.createI18n({
    mode: "en-US",
    fallbackLanguage: "zh-CN",
    onMissing: (key, language) => missing.push([key, language]),
  });
  assert.equal(instance.t("overlay.saved.saved", { count: 3 }), "Saved annotations: 3");
  assert.equal(instance.t("common.failed", { action: "Save", error: "disk full" }), "Save failed: disk full");
  assert.equal(instance.t("common.failed", { action: "Save" }), "Save failed: {error}");
  assert.equal(instance.t("settings.unknown"), "settings.unknown");
  assert.deepEqual(missing, [["settings.unknown", "en-US"]]);
});

test("the selected locale persists and can return to a system-selected locale", () => {
  const values = new Map();
  const storage = {
    getItem: (key) => values.get(key) ?? null,
    setItem: (key, value) => values.set(key, value),
  };
  const events = [];
  const instance = i18n.createI18n({
    storage,
    preferredLocales: ["zh-CN"],
  });
  assert.equal(instance.getMode(), "zh-CN");
  assert.equal(instance.getLanguage(), "zh-CN");
  instance.subscribe((event) => events.push(event));
  assert.equal(instance.setLocale("en-US"), "en-US");
  assert.equal(values.get(i18n.STORAGE_KEY), "en-US");
  assert.equal(instance.setLocale("en-US"), "en-US");
  assert.deepEqual(events, [{ mode: "en-US", language: "en-US" }]);

  const restored = i18n.createI18n({ storage, preferredLocales: ["zh-CN"] });
  assert.equal(restored.getLanguage(), "en-US");
  assert.equal(restored.setLocale("system", { preferredLocales: ["en-GB"] }), "en-US");
  assert.equal(values.get(i18n.STORAGE_KEY), "system");
  assert.equal(restored.getMode(), "system");
});

test("storage and listener failures do not break translation changes", () => {
  const storageErrors = [];
  const instance = i18n.createI18n({
    storage: {
      getItem() {
        throw new Error("denied");
      },
      setItem() {
        throw new Error("quota");
      },
    },
    onStorageError: (operation) => storageErrors.push(operation),
  });
  assert.equal(instance.getLanguage(), "zh-CN");
  assert.equal(instance.setLocale("en-US"), "en-US");
  assert.deepEqual(storageErrors, ["write"]);
  assert.throws(() => instance.subscribe("not a function"), /listener must be a function/);
});

test("DOM translation updates text, bound attributes, and the document language", () => {
  function element(attributes) {
    const values = new Map(Object.entries(attributes));
    return {
      textContent: "",
      getAttribute: (name) => values.get(name) ?? null,
      setAttribute: (name, value) => values.set(name, String(value)),
    };
  }
  const textElement = element({ "data-i18n": "settings.language.title" });
  const attributeElement = element({
    "data-i18n-attr": "aria-label:nav.home.aria;placeholder:home.connect.targetPlaceholder",
  });
  const documentRoot = {
    documentElement: { lang: "zh-CN" },
    querySelectorAll(selector) {
      if (selector === "[data-i18n]") return [textElement];
      if (selector === "[data-i18n-attr]") return [attributeElement];
      return [];
    },
  };
  const instance = i18n.createI18n({ mode: "en-US" });
  assert.equal(instance.translateDocument(documentRoot), "en-US");
  assert.equal(documentRoot.documentElement.lang, "en-US");
  assert.equal(textElement.textContent, "Choose interface language");
  assert.equal(attributeElement.getAttribute("aria-label"), "Home: consent, connection, and tasks");
  assert.equal(
    attributeElement.getAttribute("placeholder"),
    "Required for background mode, for example notepad",
  );
});

test("provider health guidance is localized and recovery actions stay bounded", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const rust = fs.readFileSync(path.join(__dirname, "..", "src", "provider_health.rs"), "utf8");
  for (const kind of [
    "missingKey",
    "invalidKey",
    "quotaExhausted",
    "rateLimited",
    "modelUnavailable",
    "serviceUnavailable",
    "network",
  ]) {
    assert.ok(catalog.languages["zh-CN"][`providerHealth.title.${kind}`]);
    assert.ok(catalog.languages["en-US"][`providerHealth.title.${kind}`]);
    assert.ok(catalog.languages["zh-CN"][`providerHealth.guidance.${kind}`]);
    assert.ok(catalog.languages["en-US"][`providerHealth.guidance.${kind}`]);
    assert.ok(rust.includes(`"${kind}"`), `Rust classifier must emit ${kind}`);
  }
  assert.ok(html.includes('id="provider-health"'));
  assert.ok(html.includes('id="provider-health-settings"'));
  assert.ok(html.includes('id="provider-health-retry"'));
  assert.match(app, /buttons\.providerHealthSettings\.addEventListener\("click", \(\) => activatePane\("models"\)\)/);
  assert.match(app, /health\.sequence <= lastRetriedProviderSequence/);
  assert.match(app, /health\.retryable/);
  assert.match(app, /activeTaskState\(next\.currentTask\)/);
  assert.match(app, /livePhaseActive\(next\.live\?\.phase\)/);
});

test("saving a planner model applies the backend disclosure snapshot instead of a stale one", () => {
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const save = app.match(/async function savePlanningModel\(\) \{([\s\S]*?)\n\}/)?.[1] ?? "";
  assert.ok(save.length > 100);
  assert.match(save, /finishBusy\(\)/);
  assert.doesNotMatch(save, /busy = false/);
});

test("speech input can manage bundled on-device models and isolate cloud credentials", () => {
  const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const rust = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const sttRust = fs.readFileSync(path.join(__dirname, "..", "src", "stt_settings.rs"), "utf8");
  const python = fs.readFileSync(
    path.join(__dirname, "..", "..", "..", "src", "freefall", "config.py"),
    "utf8",
  );

  assert.match(html, /id="stt-card"/);
  assert.match(html, /<option\s+value="local"\s+disabled/);
  assert.match(html, /id="stt-local-panel"/);
  assert.match(html, /id="stt-local-models"/);
  assert.match(html, /data-i18n="stt\.local\.capability\.notChecked"/);
  assert.match(html, /id="stt-live-blocked"[^>]+data-i18n="stt\.liveBlocked"/);
  assert.match(app, /byId\("stt-live-blocked"\)\.hidden = !localMode/);
  assert.ok(catalog.languages["zh-CN"]["stt.liveBlocked"]);
  assert.ok(catalog.languages["en-US"]["stt.liveBlocked"]);
  assert.match(html, /id="stt-api-key"[\s\S]{0,160}\btype="password"/);
  assert.match(html, /id="stt-api-key"[\s\S]{0,160}\bautocomplete="off"/);
  assert.doesNotMatch(
    html.match(/<input\b[^>]*\bid="stt-api-key"[^>]*>/s)?.[0] ?? "",
    /\bvalue\s*=/i,
  );
  for (const provider of ["openai", "gemini", "deepseek"]) {
    assert.ok(catalog.languages["zh-CN"][`stt.provider.${provider}`]);
    assert.ok(catalog.languages["en-US"][`stt.provider.${provider}`]);
  }
  assert.match(app, /invoke\("stt_settings_get"\)/);
  assert.match(app, /invoke\("save_stt_settings",\s*\{\s*settings\s*\}\)/);
  assert.match(app, /invoke\("save_stt_api_key",\s*\{\s*provider,\s*apiKey\s*\}\)/);
  assert.match(app, /invoke\("clear_stt_api_key",\s*\{\s*provider\s*\}\)/);
  assert.match(app, /invoke\("install_local_speech_model",\s*\{\s*spec\s*\}\)/);
  assert.match(app, /invoke\("cancel_local_speech_model"\)/);
  assert.match(app, /invoke\("remove_local_speech_model",\s*\{\s*spec\s*\}\)/);
  assert.match(app, /localOption\.disabled = !localAvailable/);
  assert.match(app, /model\.state\?\.kind === "ready"/);
  assert.match(sttRust, /FREEFALL_STT_LANGUAGE/);
  assert.match(rust, /stt_credentials::runtime_environment\(provider\)/);
  assert.match(rust, /LocalSpeechManager/);
  assert.match(rust, /download and verify the selected on-device speech model first/);
  assert.match(rust, /stt:google/);
  assert.match(rust, /stop_voice_input_for_runtime_change\(&state\)/);
  assert.match(python, /APP_STT_KEY_ENVS/);
  assert.match(python, /FREEFALL_APP_STT_OPENAI_API_KEY/);
  const lockScript = fs.readFileSync(path.join(__dirname, "..", "..", "..", "scripts", "dmg_brain.py"), "utf8");
  const stage = fs.readFileSync(path.join(__dirname, "..", "packaging", "stage-brain-runtime.ps1"), "utf8");
  assert.match(lockScript, /"windows":[\s\S]{0,120}BRAIN_EXTRAS/);
  assert.match(stage, /onnxruntime, onnx_asr, numpy/);
  assert.doesNotMatch(
    app,
    /(?:localStorage\.setItem|sessionStorage\.setItem)[^;\n]*(?:sttApiKey|apiKey)/i,
  );
});

test("floating orb state prioritizes confirmation, voice, Live, work, and reply safely", () => {
  const orbState = require("./orb-state.js");
  const base = {
    connected: true,
    consented: true,
    pendingConfirm: null,
    currentTask: null,
    currentAnswer: null,
    voiceInputActive: false,
    orbVoiceDown: false,
    hotkeyDown: false,
    live: { phase: "off", userActive: false, agentActive: false },
  };
  assert.equal(orbState.classify(null), "offline");
  assert.equal(orbState.classify({ ...base, connected: false }), "offline");
  assert.equal(orbState.classify({ ...base, pendingConfirm: { id: "confirm-1" } }), "confirm");
  assert.equal(
    orbState.classify({ ...base, live: { ...base.live, phase: "awaiting_consent" } }),
    "confirm",
  );
  assert.equal(orbState.classify({ ...base, orbVoiceDown: true }), "listening");
  assert.equal(orbState.classify({ ...base, voiceInputActive: true }), "listening");
  assert.equal(orbState.classify({ ...base, hotkeyDown: true }), "listening");
  assert.equal(
    orbState.classify({ ...base, currentTask: { state: "active" } }),
    "working",
  );
  assert.equal(orbState.classify({ ...base, currentAnswer: "Done." }), "reply");
  assert.equal(orbState.classify(base), "ready");
  assert.equal(
    orbState.classify({ ...base, live: { ...base.live, phase: "on", userActive: true } }),
    "liveListening",
  );
  assert.equal(
    orbState.classify({ ...base, live: { ...base.live, phase: "on", agentActive: true } }),
    "liveSpeaking",
  );
  assert.equal(
    orbState.classify({ ...base, live: { ...base.live, phase: "silent_observing" } }),
    "live",
  );
  assert.equal(
    orbState.classify({ ...base, live: { ...base.live, phase: "stopping" } }),
    "ready",
  );

  for (const state of [
    "offline",
    "confirm",
    "listening",
    "working",
    "reply",
    "live",
    "liveListening",
    "liveSpeaking",
    "ready",
  ]) {
    const key = orbState.messageKey(state);
    assert.ok(catalog.languages["zh-CN"][key], `missing Chinese orb state ${key}`);
    assert.ok(catalog.languages["en-US"][key], `missing English orb state ${key}`);
  }
});

test("floating orb is transparent, single-circle, accessible, and wired through existing boundaries", () => {
  const html = fs.readFileSync(path.join(__dirname, "orb.html"), "utf8");
  const css = fs.readFileSync(path.join(__dirname, "orb.css"), "utf8");
  const orbJs = fs.readFileSync(path.join(__dirname, "orb.js"), "utf8");
  const mainHtml = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
  const app = fs.readFileSync(path.join(__dirname, "app.js"), "utf8");
  const rust = fs.readFileSync(path.join(__dirname, "..", "src", "compact_orb.rs"), "utf8");
  const mainRust = fs.readFileSync(path.join(__dirname, "..", "src", "main.rs"), "utf8");
  const capability = JSON.parse(
    fs.readFileSync(path.join(__dirname, "..", "capabilities", "default.json"), "utf8"),
  );

  assert.match(html, /<div[\s\S]*id="orb"[\s\S]*role="button"[\s\S]*tabindex="0"[\s\S]*aria-haspopup="menu"/);
  const orbNode = html.match(/<div[\s\S]*?id="orb"[\s\S]*?>([\s\S]*?)<\/div>/)?.[1] ?? "";
  assert.equal(orbNode.trim(), "", "the floating orb must not display text inside the circle");
  assert.doesNotMatch(html, /<(?:span|p|label)[^>]*data-i18n/);
  assert.match(css, /html,\s*body[\s\S]*background:\s*transparent/);
  assert.match(css, /#orb\s*\{[\s\S]*border-radius:\s*50%/);
  assert.match(css, /prefers-reduced-motion:\s*reduce/);

  for (const command of [
    "orb_toggle_voice",
    "orb_context_menu",
    "orb_start_drag",
    "orb_restore_main",
    "get_snapshot",
  ]) {
    assert.ok(orbJs.includes(`invoke("${command}"`), `orb must invoke ${command}`);
  }
  for (const key of [
    "orb.menu.mode.dryRun",
    "orb.menu.mode.guide",
    "orb.menu.mode.drive",
    "orb.menu.mode.background",
    "orb.menu.live",
    "orb.menu.stop",
    "orb.menu.restore",
    "orb.menu.quit",
    "orb.error.notReady",
    "orb.error.confirm",
    "orb.error.liveActive",
  ]) {
    assert.ok(catalog.languages["zh-CN"][key], `missing Chinese orb key ${key}`);
    assert.ok(catalog.languages["en-US"][key], `missing English orb key ${key}`);
  }
  assert.match(orbJs, /addEventListener\("contextmenu"/);
  assert.match(orbJs, /addEventListener\("pointermove"/);
  assert.match(orbJs, /event\.key === "Enter" \|\| event\.key === " "/);
  assert.match(orbJs, /event\.key === "ContextMenu"/);
  assert.match(orbJs, /freefall-language/);
  assert.match(orbJs, /freefall-backend-event/);

  assert.match(mainHtml, /id="minimize-to-orb"/);
  assert.match(mainHtml, /data-i18n-attr="aria-label:orb\.minimize;title:orb\.minimize"/);
  assert.match(app, /minimizeToOrb:\s*byId\("minimize-to-orb"\)/);
  assert.match(app, /invoke\("minimize_to_orb"\)/);
  assert.ok(capability.windows.includes("orb"));
  assert.match(rust, /\.transparent\(true\)/);
  assert.match(rust, /\.decorations\(false\)/);
  assert.match(rust, /\.always_on_top\(true\)/);
  assert.match(rust, /\.skip_taskbar\(true\)/);
  assert.match(rust, /\.inner_size\(ORB_LOGICAL_SIZE, ORB_LOGICAL_SIZE\)/);
  assert.match(rust, /clamp_position\(/);
  assert.match(rust, /set_orb_voice\(/);
  assert.match(rust, /start_live_request\(/);
  assert.match(rust, /connect_session_request\(/);
  assert.match(mainRust, /WindowEvent::Moved\(position\)/);
  assert.match(mainRust, /schedule_save\(/);
});
