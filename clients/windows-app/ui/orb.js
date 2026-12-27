(function () {
  "use strict";

  const invoke = window.__TAURI_INTERNALS__.invoke;
  const i18n = window.FreefallI18n.createI18n({
    storage: window.localStorage,
    navigator: window.navigator,
    fallbackLanguage: "zh-CN",
  });
  const orbState = window.FreefallOrbState;
  const orb = document.getElementById("orb");

  let snapshot = null;
  let flashKey = null;
  let flashTimer = null;
  let drag = null;

  function currentState() {
    return orbState.classify(snapshot);
  }

  function refresh() {
    i18n.translateDocument();
    const state = currentState();
    const key = flashKey ?? orbState.messageKey(state);
    document.body.dataset.state = flashKey ? "error" : state;
    orb.setAttribute("aria-label", i18n.t(key));
    orb.setAttribute("aria-pressed", String(state === "listening" || state === "liveListening"));
    orb.title = i18n.t(key);
  }

  function errorKey() {
    const state = currentState();
    if (state === "confirm") return "orb.error.confirm";
    if (state === "offline") return "orb.error.notReady";
    if (state === "live" || state === "liveListening" || state === "liveSpeaking") {
      return "orb.error.liveActive";
    }
    return "orb.error.generic";
  }

  function flashError(key = errorKey()) {
    flashKey = key;
    clearTimeout(flashTimer);
    refresh();
    flashTimer = setTimeout(() => {
      flashKey = null;
      refresh();
    }, 1500);
  }

  function applySnapshot(next) {
    if (!next || typeof next !== "object") return;
    snapshot = next;
    refresh();
  }

  async function refreshSnapshot() {
    try {
      applySnapshot(await invoke("get_snapshot"));
    } catch {
      applySnapshot(null);
    }
  }

  async function toggleVoice() {
    if (drag) return;
    try {
      const next = await invoke("orb_toggle_voice");
      if (next) applySnapshot(next);
      else await refreshSnapshot();
    } catch {
      flashError();
      await refreshSnapshot();
    }
  }

  function menuLabels() {
    return {
      status: i18n.t(orbState.messageKey(currentState())),
      modeDryRun: i18n.t("orb.menu.mode.dryRun"),
      modeGuide: i18n.t("orb.menu.mode.guide"),
      modeDrive: i18n.t("orb.menu.mode.drive"),
      modeBackground: i18n.t("orb.menu.mode.background"),
      live: i18n.t("orb.menu.live"),
      stop: i18n.t("orb.menu.stop"),
      restore: i18n.t("orb.menu.restore"),
      quit: i18n.t("orb.menu.quit"),
    };
  }

  async function openMenu() {
    try {
      await invoke("orb_context_menu", { labels: menuLabels() });
    } catch {
      flashError(errorKey());
    }
  }

  function cancelDragCapture(pointerId) {
    if (pointerId === undefined) return;
    try {
      orb.releasePointerCapture(pointerId);
    } catch {}
  }

  orb.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    drag = {
      pointerId: event.pointerId,
      startX: event.screenX,
      startY: event.screenY,
      moved: false,
    };
    try {
      orb.setPointerCapture(event.pointerId);
    } catch {}
  });

  orb.addEventListener("pointermove", (event) => {
    if (!drag || drag.pointerId !== event.pointerId || drag.moved) return;
    const moved = Math.hypot(event.screenX - drag.startX, event.screenY - drag.startY);
    if (moved < 4) return;
    drag.moved = true;
    cancelDragCapture(event.pointerId);
    invoke("orb_start_drag").catch(() => {
      drag = null;
      flashError(errorKey());
    });
  });

  function finishPointer(event, cancelled) {
    if (!drag || drag.pointerId !== event.pointerId) return;
    const moved = drag.moved;
    drag = null;
    cancelDragCapture(event.pointerId);
    if (!cancelled && !moved) void toggleVoice();
  }

  orb.addEventListener("pointerup", (event) => finishPointer(event, false));
  orb.addEventListener("pointercancel", (event) => finishPointer(event, true));

  window.addEventListener("contextmenu", (event) => {
    event.preventDefault();
    drag = null;
    void openMenu();
  });

  window.addEventListener("keydown", (event) => {
    if (event.repeat) return;
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      void toggleVoice();
      return;
    }
    if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
      event.preventDefault();
      void openMenu();
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      invoke("orb_restore_main").catch(() => {});
    }
  });

  window.addEventListener("storage", (event) => {
    if (event.key !== null && event.key !== "freefall-language") return;
    try {
      i18n.setLocale(localStorage.getItem("freefall-language") ?? "system", { persist: false });
    } catch {}
    refresh();
  });

  window.addEventListener("focus", () => {
    void refreshSnapshot();
  });

  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") void refreshSnapshot();
  });

  async function subscribeTauriEvent(eventName, handler) {
    const publicEvents = window.__TAURI__?.event;
    if (publicEvents?.listen) {
      return publicEvents.listen(eventName, handler);
    }
    const internals = window.__TAURI_INTERNALS__;
    if (!internals?.transformCallback) {
      throw new Error("Tauri event API is unavailable");
    }
    const callback = internals.transformCallback(handler);
    const eventId = await invoke("plugin:event|listen", {
      event: eventName,
      target: { kind: "Any" },
      handler: callback,
    });
    return async () => {
      internals.unregisterCallback?.(callback);
      await invoke("plugin:event|unlisten", { event: eventName, eventId });
    };
  }

  async function start() {
    refresh();
    await refreshSnapshot();
    try {
      await subscribeTauriEvent("freefall-backend-event", (event) => {
        const next = event.payload?.snapshot;
        if (!next) return;
        if (snapshot && next.protocolVersion !== snapshot.protocolVersion) return;
        if (!snapshot || next.revision >= snapshot.revision) applySnapshot(next);
      });
    } catch {
      setInterval(refreshSnapshot, 1500);
    }
  }

  void start();
})();
