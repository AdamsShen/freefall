(function (root, factory) {
  const api = factory();
  if (typeof module === "object" && module.exports) {
    module.exports = api;
  }
  if (root) {
    root.FreefallLiveSettings = api;
  }
})(typeof globalThis !== "undefined" ? globalThis : this, function () {
  "use strict";

  const PROVIDERS = Object.freeze([
    "gemini_live",
    "openai_realtime",
    "qwen_omni",
  ]);
  const ALIASES = Object.freeze({
    gemini: "gemini_live",
    gemini_live: "gemini_live",
    openai: "openai_realtime",
    openai_realtime: "openai_realtime",
    qwen: "qwen_omni",
    qwen_omni: "qwen_omni",
  });

  function normalizeProvider(value) {
    if (typeof value !== "string") return null;
    const normalized = value.trim().toLowerCase().replace(/-/g, "_");
    return ALIASES[normalized] ?? null;
  }

  function normalizeStatuses(value) {
    if (!value || typeof value !== "object") return null;
    const read = (...names) => {
      for (const name of names) {
        if (typeof value[name] === "boolean") return value[name];
      }
      return undefined;
    };
    const gemini = read("gemini", "gemini_live", "geminiLive");
    const openai = read("openai", "openai_realtime", "openaiRealtime");
    const qwen = read("qwen", "qwen_omni", "qwenOmni");
    if ([gemini, openai, qwen].every((configured) => configured === undefined)) {
      return null;
    }
    return Object.freeze({
      gemini_live: Boolean(gemini),
      openai_realtime: Boolean(openai),
      qwen_omni: Boolean(qwen),
    });
  }

  function updateKeyConfigured(current, provider, configured) {
    if (!PROVIDERS.includes(provider)) {
      throw new TypeError("unknown live provider");
    }
    return Object.freeze({
      ...current,
      [provider]: Boolean(configured),
    });
  }

  return Object.freeze({
    PROVIDERS,
    normalizeProvider,
    normalizeStatuses,
    updateKeyConfigured,
  });
});
