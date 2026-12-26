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
  assert.match(app, /async function changeSessionMode\(\)[\s\S]*?connectFromControls\(\)/);
  assert.match(app, /async function setLiveEnabled\(enabled\)[\s\S]*?if \(enabled\)[\s\S]*?connectFromControls\(\)[\s\S]*?invoke\("live_start"\)/);
  assert.doesNotMatch(app, /buttons\.liveStart/);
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
