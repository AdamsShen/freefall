(function (root, factory) {
  if (typeof module === "object" && module.exports) {
    module.exports = factory(require("./i18n-catalog.js"), root);
  } else {
    root.FreefallI18n = factory(root.FreefallI18nCatalog, root);
  }
})(typeof globalThis !== "undefined" ? globalThis : this, function (catalog, root) {
  "use strict";

  const STORAGE_KEY = "freefall-language";
  const MODE_SYSTEM = "system";
  const SUPPORTED_LANGUAGES = Object.freeze(["zh-CN", "en-US"]);
  const SUPPORTED_MODES = Object.freeze([MODE_SYSTEM, ...SUPPORTED_LANGUAGES]);
  const DEFAULT_LANGUAGE = catalog?.defaultLanguage ?? "zh-CN";

  function normalizeLanguage(value) {
    if (typeof value !== "string") return null;
    const tag = value.trim().replace(/_/g, "-").toLowerCase();
    if (!tag) return null;
    if (tag === "zh" || tag.startsWith("zh-")) return "zh-CN";
    if (tag === "en" || tag.startsWith("en-")) return "en-US";
    return null;
  }

  function normalizeMode(value) {
    if (typeof value === "string" && value.trim().toLowerCase() === MODE_SYSTEM) {
      return MODE_SYSTEM;
    }
    return normalizeLanguage(value) ?? DEFAULT_LANGUAGE;
  }

  function preferredLocalesFrom(navigatorLike) {
    if (!navigatorLike) return [];
    if (Array.isArray(navigatorLike.languages) && navigatorLike.languages.length) {
      return navigatorLike.languages;
    }
    return navigatorLike.language ? [navigatorLike.language] : [];
  }

  function resolveLanguage(mode, preferredLocales = [], fallbackLanguage = DEFAULT_LANGUAGE) {
    const fallback = normalizeLanguage(fallbackLanguage) ?? DEFAULT_LANGUAGE;
    const normalizedMode = normalizeMode(mode);
    if (normalizedMode !== MODE_SYSTEM) return normalizedMode;
    const candidates = Array.isArray(preferredLocales) ? preferredLocales : [preferredLocales];
    for (const candidate of candidates) {
      const normalized = normalizeLanguage(candidate);
      if (normalized) return normalized;
    }
    return fallback;
  }

  function interpolate(template, values) {
    if (!values || typeof values !== "object") return template;
    return template.replace(/\{([a-zA-Z0-9_]+)\}/g, (placeholder, name) => {
      const value = values[name];
      return value === undefined || value === null ? placeholder : String(value);
    });
  }

  function parseAttributeBindings(binding) {
    if (typeof binding !== "string") return [];
    return binding
      .split(";")
      .map((part) => part.trim())
      .filter(Boolean)
      .map((part) => {
        const separator = part.indexOf(":");
        if (separator <= 0) return null;
        const attribute = part.slice(0, separator).trim();
        const key = part.slice(separator + 1).trim();
        return attribute && key ? { attribute, key } : null;
      })
      .filter(Boolean);
  }

  function createI18n(options = {}) {
    const storage = options.storage ?? null;
    const fallbackLanguage = normalizeLanguage(options.fallbackLanguage) ?? DEFAULT_LANGUAGE;
    let preferredLocales = preferredLocalesFrom(options.navigator ?? root?.navigator);
    if (Array.isArray(options.preferredLocales)) preferredLocales = [...options.preferredLocales];
    let storedMode = options.mode;
    if (storedMode === undefined && storage) {
      try {
        storedMode = storage.getItem(STORAGE_KEY);
      } catch {
        storedMode = undefined;
      }
    }
    let mode = normalizeMode(storedMode ?? fallbackLanguage);
    let language = resolveLanguage(mode, preferredLocales, fallbackLanguage);
    const listeners = new Set();

    function messageFor(key, requestedLanguage) {
      const primary = catalog.languages[requestedLanguage];
      if (primary && Object.prototype.hasOwnProperty.call(primary, key)) {
        return primary[key];
      }
      if (requestedLanguage !== fallbackLanguage) {
        const fallback = catalog.languages[fallbackLanguage];
        if (fallback && Object.prototype.hasOwnProperty.call(fallback, key)) {
          return fallback[key];
        }
      }
      return undefined;
    }

    function t(key, values = {}, requestedLanguage = language) {
      const requested = normalizeLanguage(requestedLanguage) ?? language;
      const message = messageFor(key, requested);
      if (message === undefined) {
        options.onMissing?.(key, requested);
        return key;
      }
      return interpolate(message, values);
    }

    function has(key, requestedLanguage = language) {
      const requested = normalizeLanguage(requestedLanguage) ?? language;
      return messageFor(key, requested) !== undefined;
    }

    function setLocale(nextMode, changeOptions = {}) {
      const normalizedMode = normalizeMode(nextMode);
      if (Array.isArray(changeOptions.preferredLocales)) {
        preferredLocales = [...changeOptions.preferredLocales];
      }
      const nextLanguage = resolveLanguage(
        normalizedMode,
        changeOptions.preferredLocales ?? preferredLocales,
        fallbackLanguage,
      );
      const changed = normalizedMode !== mode || nextLanguage !== language;
      mode = normalizedMode;
      language = nextLanguage;
      if (changeOptions.persist !== false && storage) {
        try {
          storage.setItem(STORAGE_KEY, mode);
        } catch {
          options.onStorageError?.("write");
        }
      }
      if (changed) {
        for (const listener of listeners) {
          listener({ mode, language });
        }
      }
      return language;
    }

    function translateDocument(documentRoot = root?.document) {
      if (!documentRoot) return language;
      if (documentRoot.documentElement) {
        documentRoot.documentElement.lang = language;
      }
      for (const element of documentRoot.querySelectorAll("[data-i18n]")) {
        const key = element.getAttribute("data-i18n");
        if (key) element.textContent = t(key);
      }
      for (const element of documentRoot.querySelectorAll("[data-i18n-attr]")) {
        const bindings = parseAttributeBindings(element.getAttribute("data-i18n-attr"));
        for (const { attribute, key } of bindings) {
          element.setAttribute(attribute, t(key));
        }
      }
      return language;
    }

    function subscribe(listener) {
      if (typeof listener !== "function") {
        throw new TypeError("i18n listener must be a function");
      }
      listeners.add(listener);
      return () => listeners.delete(listener);
    }

    return Object.freeze({
      getMode: () => mode,
      getLanguage: () => language,
      setLocale,
      t,
      has,
      translateDocument,
      subscribe,
    });
  }

  return Object.freeze({
    STORAGE_KEY,
    MODE_SYSTEM,
    SUPPORTED_LANGUAGES,
    SUPPORTED_MODES,
    DEFAULT_LANGUAGE,
    normalizeLanguage,
    normalizeMode,
    resolveLanguage,
    interpolate,
    parseAttributeBindings,
    createI18n,
  });
});
