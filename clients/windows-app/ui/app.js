const invoke = window.__TAURI_INTERNALS__.invoke;
const i18n = window.FreefallI18n.createI18n({
  storage: window.localStorage,
  navigator: window.navigator,
  fallbackLanguage: "zh-CN",
});
const liveSettings = window.FreefallLiveSettings;

const byId = (id) => document.getElementById(id);
const paneButtons = [...document.querySelectorAll(".nav-item[data-pane]")];
const sidebarResizer = byId("sidebar-resizer");
const sidebarToggle = byId("sidebar-toggle");
const navTooltip = byId("nav-tooltip");
const SIDEBAR_WIDTH_KEY = "freefall-sidebar-width";
const SIDEBAR_EXPANDED_WIDTH_KEY = "freefall-sidebar-expanded-width";
const SIDEBAR_DEFAULT_WIDTH = 232;
const SIDEBAR_MIN_WIDTH = 76;
const SIDEBAR_MAX_WIDTH = 320;
const SIDEBAR_COMPACT_WIDTH = 150;
const paneMeta = {
  home: ["pane.work", "pane.home"],
  voice: ["pane.work", "pane.voice"],
  teaching: ["pane.work", "pane.teaching"],
  history: ["pane.records", "pane.history"],
  models: ["pane.app", "pane.models"],
  system: ["pane.app", "pane.system"],
};
const buttons = {
  request: byId("request"),
  approve: byId("approve"),
  deny: byId("deny"),
  driveRequest: byId("drive-request"),
  driveApprove: byId("drive-approve"),
  driveDeny: byId("drive-deny"),
  quit: byId("quit"),
  historyRefresh: byId("history-refresh"),
  historySearch: byId("history-search"),
  liveOverlay: byId("live-overlay-toggle"),
  liveConsent: byId("live-consent"),
  liveStop: byId("live-stop"),
  sessionMode: byId("session-mode"),
  speechEnabled: byId("speech-enabled"),
  speechVoice: byId("speech-voice"),
  speechEngine: byId("speech-engine"),
  speechRate: byId("speech-rate"),
  speechApiKey: byId("speech-api-key"),
  speechKeySave: byId("speech-key-save"),
  speechKeyClear: byId("speech-key-clear"),
  speechTest: byId("speech-test"),
  speechStop: byId("speech-stop"),
  liveProviderSelect: byId("live-provider-select"),
  sessionConnect: byId("session-connect"),
  taskSubmit: byId("task-submit"),
  confirmApprove: byId("confirm-approve"),
  confirmDeny: byId("confirm-deny"),
  drawingCapture: byId("drawing-capture"),
  overlayClear: byId("overlay-clear"),
  overlayPause: byId("overlay-pause"),
  overlayResume: byId("overlay-resume"),
  lessonPrevious: byId("lesson-previous"),
  lessonNext: byId("lesson-next"),
  overlaySave: byId("overlay-save"),
  overlayRestore: byId("overlay-restore"),
  overlayDeleteSaved: byId("overlay-delete-saved"),
  languageSelect: byId("language-select"),
  magpieGateway: byId("magpie-gateway"),
  magpieModel: byId("magpie-model"),
  magpieDetect: byId("magpie-detect"),
  magpieApply: byId("magpie-apply"),
};
const liveKeyViews = {
  gemini_live: {
    input: byId("live-key-gemini"),
    save: byId("live-key-save-gemini"),
    clear: byId("live-key-clear-gemini"),
    state: byId("live-key-state-gemini"),
  },
  openai_realtime: {
    input: byId("live-key-openai"),
    save: byId("live-key-save-openai"),
    clear: byId("live-key-clear-openai"),
    state: byId("live-key-state-openai"),
  },
  qwen_omni: {
    input: byId("live-key-qwen"),
    save: byId("live-key-save-qwen"),
    clear: byId("live-key-clear-qwen"),
    state: byId("live-key-state-qwen"),
  },
};

let snapshot;
let busy = false;
let appliedSessionMode = "dry-run";
let pendingBackendSnapshot;
let historyLoaded = false;
let historyRecords = [];
let historyQuery = "";
let historySearchTimer;
let historyEventTimer;
let selectedHistoryId;
let magpieModels = [];
let magpieStatus = { kind: "idle" };
let liveProvider = "gemini_live";
let liveProviderState = "checking";
let liveKeyLoadState = "checking";
let liveKeyConfigured = {
  gemini_live: false,
  openai_realtime: false,
  qwen_omni: false,
};
let liveProviderNotice = null;
let liveKeyNotice = null;
const backendEvents = { mode: "starting", lastKind: null, error: null };

const clockParts = [
  ["see", "clock.see"],
  ["send", "clock.send"],
  ["think", "clock.think"],
  ["act", "clock.act"],
  ["app", "clock.app"],
  ["check", "clock.check"],
];

const historyGroups = ["today", "yesterday", "earlier"];
const historyStateKeys = {
  done: "history.state.done",
  stopped: "history.state.stopped",
  active: "history.state.active",
  queued: "history.state.queued",
  failed: "history.state.failed",
};
const historyStepStatusKeys = {
  done: "history.stepStatus.done",
  active: "history.stepStatus.active",
  waiting: "history.stepStatus.waiting",
  todo: "history.stepStatus.todo",
  failed: "history.stepStatus.failed",
};
const modeKeys = {
  "dry-run": "mode.dryRun",
  guide: "mode.guide",
  drive: "mode.drive",
  background: "mode.background",
};
const livePhaseKeys = {
  off: "live.phase.off",
  awaiting_consent: "live.phase.awaiting_consent",
  starting: "live.phase.starting",
  on: "live.phase.on",
  silent_observing: "live.phase.silent_observing",
  interrupted: "live.phase.interrupted",
  stopping: "live.phase.stopping",
  failed: "live.phase.failed",
};
const speechStatusKeys = {
  disabled: "speech.status.disabled",
  ready: "speech.status.ready",
  speaking: "speech.status.speaking",
  error: "speech.status.error",
};
const liveProviderKeys = {
  gemini_live: "liveSetup.provider.gemini",
  openai_realtime: "liveSetup.provider.openai",
  qwen_omni: "liveSetup.provider.qwen",
};
const liveKeyStatusKeys = {
  checking: "liveSetup.status.checking",
  configured: "liveSetup.status.configured",
  missing: "liveSetup.status.notConfigured",
  unavailable: "liveSetup.status.unavailable",
};

function translated(key, fallback = key) {
  return key ? i18n.t(key) : fallback;
}

function translatedStatus(keys, value, fallbackKey = "common.disabled") {
  if (value === null || value === undefined || value === "") return i18n.t(fallbackKey);
  return translated(keys[value], String(value));
}

function node(tag, className, text) {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text !== undefined) element.textContent = text;
  return element;
}

function activatePane(name, persist = true) {
  if (!paneMeta[name]) return;
  document.body.dataset.pane = name;
  for (const button of paneButtons) {
    const active = button.dataset.pane === name;
    button.classList.toggle("active", active);
    if (active) button.setAttribute("aria-current", "page");
    else button.removeAttribute("aria-current");
  }
  const [eyebrowKey, titleKey] = paneMeta[name];
  byId("pane-eyebrow").textContent = i18n.t(eyebrowKey);
  byId("pane-title").textContent = i18n.t(titleKey);
  if (persist) {
    try {
      localStorage.setItem("freefall-pane", name);
    } catch {}
  }
}

function applySidebarWidth(width, persist = true) {
  const next = Math.round(
    Math.min(SIDEBAR_MAX_WIDTH, Math.max(SIDEBAR_MIN_WIDTH, Number(width) || SIDEBAR_DEFAULT_WIDTH)),
  );
  const compact = next < SIDEBAR_COMPACT_WIDTH;
  document.documentElement.style.setProperty("--sidebar-width", `${next}px`);
  document.body.classList.toggle("sidebar-compact", compact);
  sidebarResizer.setAttribute("aria-valuenow", String(next));
  const label = i18n.t(compact ? "nav.sidebar.expand" : "nav.sidebar.collapse");
  sidebarToggle.setAttribute("aria-expanded", String(!compact));
  sidebarToggle.setAttribute("aria-label", label);
  sidebarToggle.title = label;
  sidebarToggle.firstElementChild.textContent = compact ? "›" : "‹";
  if (persist) {
    try {
      localStorage.setItem(SIDEBAR_WIDTH_KEY, String(next));
      if (!compact) localStorage.setItem(SIDEBAR_EXPANDED_WIDTH_KEY, String(next));
    } catch {}
  }
}

function positionNavTooltip(button) {
  const anchor = button.getBoundingClientRect();
  const rect = navTooltip.getBoundingClientRect();
  let left = anchor.right + 12;
  if (left + rect.width > window.innerWidth - 8) {
    left = window.innerWidth - rect.width - 8;
  }
  const top = Math.max(8, Math.min(window.innerHeight - rect.height - 8, anchor.top + (anchor.height - rect.height) / 2));
  navTooltip.style.left = `${Math.max(8, left)}px`;
  navTooltip.style.top = `${top}px`;
}

function showNavTooltip(button) {
  const text = button.dataset.tip;
  if (!text) return;
  navTooltip.textContent = text;
  navTooltip.hidden = false;
  positionNavTooltip(button);
}

function hideNavTooltip() {
  navTooltip.hidden = true;
}

function initializeSidebarControls() {
  let savedWidth = SIDEBAR_DEFAULT_WIDTH;
  let expandedWidth = SIDEBAR_DEFAULT_WIDTH;
  try {
    savedWidth = Number(localStorage.getItem(SIDEBAR_WIDTH_KEY)) || SIDEBAR_DEFAULT_WIDTH;
    const savedExpanded = Number(localStorage.getItem(SIDEBAR_EXPANDED_WIDTH_KEY));
    if (savedExpanded >= SIDEBAR_COMPACT_WIDTH && savedExpanded <= SIDEBAR_MAX_WIDTH) {
      expandedWidth = savedExpanded;
    } else if (savedWidth >= SIDEBAR_COMPACT_WIDTH) {
      expandedWidth = savedWidth;
    }
  } catch {}
  applySidebarWidth(savedWidth, false);

  sidebarToggle.addEventListener("click", () => {
    const current = Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--sidebar-width"));
    if (document.body.classList.contains("sidebar-compact")) {
      applySidebarWidth(expandedWidth);
    } else {
      expandedWidth = current;
      try {
        localStorage.setItem(SIDEBAR_EXPANDED_WIDTH_KEY, String(current));
      } catch {}
      applySidebarWidth(SIDEBAR_MIN_WIDTH);
    }
  });

  sidebarResizer.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    event.preventDefault();
    const startX = event.clientX;
    const startWidth = Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--sidebar-width"));
    document.body.classList.add("sidebar-resizing");
    sidebarResizer.setPointerCapture(event.pointerId);
    const move = (moveEvent) => applySidebarWidth(startWidth + moveEvent.clientX - startX, false);
    const stop = () => {
      document.body.classList.remove("sidebar-resizing");
      sidebarResizer.removeEventListener("pointermove", move);
      sidebarResizer.removeEventListener("pointerup", stop);
      sidebarResizer.removeEventListener("pointercancel", stop);
      const width = Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--sidebar-width"));
      applySidebarWidth(width);
    };
    sidebarResizer.addEventListener("pointermove", move);
    sidebarResizer.addEventListener("pointerup", stop);
    sidebarResizer.addEventListener("pointercancel", stop);
  });

  sidebarResizer.addEventListener("keydown", (event) => {
    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const current = Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--sidebar-width"));
    const step = event.shiftKey ? 32 : 16;
    if (event.key === "Home") applySidebarWidth(SIDEBAR_MIN_WIDTH);
    else if (event.key === "End") applySidebarWidth(SIDEBAR_MAX_WIDTH);
    else applySidebarWidth(current + (event.key === "ArrowRight" ? step : -step));
  });

  sidebarResizer.addEventListener("dblclick", () => applySidebarWidth(SIDEBAR_DEFAULT_WIDTH));
}

function renderPaneAvailability(features) {
  if (!features) return;
  for (const button of paneButtons) {
    const feature = button.dataset.feature;
    if (feature) button.hidden = !features[feature];
  }
  const current = paneButtons.find((button) => button.dataset.pane === document.body.dataset.pane);
  if (!current || current.hidden) activatePane("home", false);
}

function formatDuration(milliseconds) {
  if (milliseconds === null || milliseconds === undefined) return "—";
  if (milliseconds < 1000) return `${milliseconds.toFixed(0)} ms`;
  if (milliseconds < 60_000) return `${(milliseconds / 1000).toFixed(1)} s`;
  return `${(milliseconds / 60_000).toFixed(1)} min`;
}

function groupLabel(timestamp) {
  if (!timestamp) return "earlier";
  const value = new Date(timestamp);
  const now = new Date();
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const day = new Date(value.getFullYear(), value.getMonth(), value.getDate()).getTime();
  const difference = Math.round((today - day) / 86_400_000);
  if (difference === 0) return "today";
  if (difference === 1) return "yesterday";
  return "earlier";
}

function historyEmpty(title, description) {
  const wrapper = node("div", "history-empty");
  wrapper.append(node("strong", "", title), node("p", "", description));
  return wrapper;
}

function renderHistoryList() {
  const list = byId("history-list");
  list.replaceChildren();
  byId("history-count").textContent = i18n.t("history.count", { count: historyRecords.length });
  if (!historyRecords.length) {
    list.append(
      historyEmpty(
        i18n.t(historyQuery ? "history.empty.matchingTitle" : "history.empty.noneTitle"),
        i18n.t(historyQuery ? "history.empty.matchingBody" : "history.empty.noneBody"),
      ),
    );
    return;
  }
  const groups = new Map();
  for (const record of historyRecords) {
    const label = groupLabel(record.startedAtMs);
    if (!groups.has(label)) groups.set(label, []);
    groups.get(label).push(record);
  }
  for (const groupKey of historyGroups) {
    const records = groups.get(groupKey);
    if (!records?.length) continue;
    list.append(node("h3", "history-group", i18n.t(`history.group.${groupKey}`)));
    for (const record of records) {
      const button = node("button", `history-row${record.id === selectedHistoryId ? " selected" : ""}`);
      button.type = "button";
      button.append(node("strong", "", record.title?.trim() || i18n.t("history.untitled")));
      const meta = node("span", "history-row-meta");
      meta.append(
        node("span", `state-dot state-${record.state}`, translatedStatus(historyStateKeys, record.state, "history.state.failed")),
        node("span", "", formatDuration(record.durationMs)),
        node("span", "", i18n.t("history.stepCount", { count: record.steps?.length ?? 0 })),
      );
      button.append(meta);
      button.addEventListener("click", () => selectHistory(record.id));
      list.append(button);
    }
  }
}

function renderClockBar(step) {
  const wrapper = node("div", "clock-block");
  const bar = node("div", "clock-bar");
  const clocks = step.clocks ?? {};
  const present = clockParts.filter(([key]) => clocks[key] !== null && clocks[key] !== undefined);
  if (!present.length) {
    bar.append(node("span", "clock-empty", i18n.t("common.missing")));
  } else {
    for (const [key, labelKey] of present) {
      const value = Math.max(0, Number(clocks[key]));
      const segment = node("span", `clock-segment clock-${key}`);
      segment.style.flexGrow = String(Math.max(value, 0.001));
      segment.title = `${i18n.t(labelKey)}: ${formatDuration(value)}`;
      bar.append(segment);
    }
  }
  wrapper.append(bar);
  const legend = node("div", "clock-legend");
  for (const [key, labelKey] of clockParts) {
    const value = clocks[key];
    legend.append(node("span", value == null ? "missing" : "", `${i18n.t(labelKey)} ${formatDuration(value)}`));
  }
  wrapper.append(legend);
  return wrapper;
}

function selectHistory(id) {
  selectedHistoryId = id;
  const record = historyRecords.find((item) => item.id === id);
  if (!record) return;
  renderHistoryList();
  const detail = byId("history-detail");
  detail.replaceChildren();
  detail.append(
    node(
      "p",
      "eyebrow",
      `${translatedStatus(modeKeys, record.mode)} · ${translatedStatus(historyStateKeys, record.state, "history.state.failed")}`,
    ),
    node("h3", "detail-title", record.title?.trim() || i18n.t("history.untitled")),
  );
  if (record.titleRedacted) {
    detail.append(node("p", "notice", i18n.t("history.sensitiveReplay")));
  }
  const actions = node("div", "detail-actions");
  const replay = node("button", "primary", i18n.t("history.replay"));
  replay.type = "button";
  replay.disabled = record.titleRedacted || !record.title?.trim();
  replay.addEventListener("click", async () => {
    try {
      await invoke("history_replay", { taskId: record.id });
      detail.append(node("p", "result ok", i18n.t("history.replaySent")));
    } catch (error) {
      detail.append(node("p", "result bad", i18n.t("history.replayFailed", { error })));
    }
  });
  const copy = node("button", "ghost", i18n.t("history.copy"));
  copy.type = "button";
  copy.addEventListener("click", async () => {
    try {
      const log = await invoke("history_log", { taskId: record.id });
      await navigator.clipboard.writeText(log);
      copy.textContent = i18n.t("history.copied");
    } catch (error) {
      detail.append(node("p", "result bad", i18n.t("history.copyFailed", { error })));
    }
  });
  actions.append(replay, copy);
  detail.append(actions);

  if (record.notes?.length) {
    const notes = node("div", "history-notes");
    for (const note of record.notes) notes.append(node("p", "", note));
    detail.append(notes);
  }
  const steps = node("div", "history-steps");
  if (!record.steps?.length) {
    steps.append(node("p", "muted", i18n.t("history.noSteps")));
  }
  for (const [index, step] of (record.steps ?? []).entries()) {
    const item = node("article", "history-step");
    const heading = node("div", "step-heading");
    heading.append(
      node("span", "step-index", String(index + 1)),
      node("strong", "", step.text || step.line),
      node(
        "span",
        `step-status status-${step.status}`,
        translatedStatus(
          historyStepStatusKeys,
          step.ok ? step.status : "failed",
          "history.stepStatus.failed",
        ),
      ),
    );
    item.append(heading, renderClockBar(step));
    if (step.waitedMs != null) {
      item.append(
        node("p", "wait-note", i18n.t("history.wait", { duration: formatDuration(step.waitedMs) })),
      );
    }
    steps.append(item);
  }
  detail.append(steps);
}

async function refreshHistory(query = historyQuery) {
  if (!snapshot?.features?.historyV2) return;
  historyQuery = query;
  byId("history-search").value = query;
  try {
    historyRecords = await invoke("history_list", { query });
    historyLoaded = true;
    const warning = byId("history-warning");
    warning.hidden = !snapshot.historyWarning;
    warning.textContent = snapshot.historyWarning ?? "";
    renderHistoryList();
    if (historyRecords.some((record) => record.id === selectedHistoryId)) {
      selectHistory(selectedHistoryId);
    } else if (historyRecords.length) {
      selectHistory(historyRecords[0].id);
    } else {
      selectedHistoryId = undefined;
      byId("history-detail").replaceChildren(
        historyEmpty(
          i18n.t("history.empty.detailTitle"),
          i18n.t("history.empty.detailBody"),
        ),
      );
    }
  } catch (error) {
    byId("history-list").replaceChildren(
      node("p", "notice", i18n.t("history.unavailable", { error })),
    );
  }
}

function renderLive(live) {
  byId("live-card").hidden = !snapshot.features?.liveDuplex;
  const livePhase = byId("live-phase");
  livePhase.textContent = translatedStatus(livePhaseKeys, live.phase, "live.phase.off");
  livePhase.classList.toggle("ready", ["on", "silent_observing"].includes(live.phase));
  livePhase.classList.toggle(
    "waiting",
    ["awaiting_consent", "starting", "interrupted", "stopping"].includes(live.phase),
  );
  livePhase.classList.toggle("bad", live.phase === "failed");
  byId("live-provider").textContent = i18n.t("live.provider", {
    provider: live.provider ?? i18n.t("live.providerUnset"),
  });
  byId("live-format").textContent = `${live.audioRate ?? 24_000} Hz · mono · PCM16${live.fps != null ? ` · ${live.fps} fps` : ""}`;
  byId("live-activity").textContent = live.userActive
    ? i18n.t("live.activity.user")
    : live.agentActive
      ? i18n.t("live.activity.agent")
      : i18n.t("live.activity.idle");
  byId("live-generation").textContent = i18n.t("live.generation", { generation: live.generation });
  byId("live-audio-status").textContent = audioStatusLabel(snapshot.audioStatus);
  byId("live-error").textContent = live.error ?? "";
  const liveDesired = ["awaiting_consent", "starting", "on", "silent_observing", "interrupted"].includes(
    live.phase,
  );
  buttons.liveOverlay.checked = liveDesired;
  if (liveDesired) byId("live-details").open = true;
  buttons.liveConsent.hidden = live.phase !== "awaiting_consent";
  buttons.liveOverlay.disabled = busy || live.phase === "stopping";
  buttons.liveStop.disabled = busy || ["off", "failed"].includes(live.phase);
  buttons.liveStop.textContent =
    live.phase === "stopping" ? i18n.t("live.stopping") : i18n.t("live.stop");

  const transcripts = byId("live-transcripts");
  transcripts.replaceChildren();
  for (const line of live.transcripts ?? []) {
    const item = node("p", `transcript transcript-${line.role}${line.final ? " final" : " partial"}`);
    item.append(
      node("strong", "", line.role === "user" ? i18n.t("live.role.you") : "Freefall"),
      document.createTextNode(line.text),
    );
    transcripts.append(item);
  }
}

function audioStatusLabel(status) {
  if (!status) return i18n.t("live.audio.off");
  if (status.toLowerCase().includes("audio unavailable")) return i18n.t("live.audio.unavailable");
  if (status.toLowerCase().includes("active")) return i18n.t("live.audio.ready");
  return status;
}

function speechRateLabel(rate) {
  if (rate < 0.35) return i18n.t("speech.rate.slow");
  if (rate > 0.65) return i18n.t("speech.rate.fast");
  return i18n.t("speech.rate.normal");
}

function renderSpeech(speech) {
  const current = speech ?? {
    enabled: false,
    engine: "system",
    rate: 0.5,
    status: "disabled",
    error: null,
  };
  buttons.speechEnabled.checked = Boolean(current.enabled);
  const cloudVoice = current.engine === "openai";
  buttons.speechEngine.value = cloudVoice ? "openai" : "system";
  byId("speech-voice-label").textContent = i18n.t(
    cloudVoice ? "speech.voice.cloudLabel" : "speech.voice.systemLabel",
  );
  byId("speech-engine-help").textContent = cloudVoice
    ? i18n.t("speech.help.cloud")
    : i18n.t("speech.help.system");
  const voices = Array.isArray(current.voices) ? current.voices : [];
  byId("speech-key-panel").hidden = !cloudVoice;
  byId("speech-key-state").textContent = i18n.t(
    current.openaiConfigured ? "speech.key.configured" : "speech.key.notConfigured",
  );
  buttons.speechApiKey.disabled = busy;
  buttons.speechKeySave.disabled = busy || !cloudVoice;
  buttons.speechKeyClear.disabled = busy || !current.openaiConfigured;
  buttons.speechVoice.replaceChildren();
  const defaultVoice = node(
    "option",
    "",
    i18n.t(cloudVoice ? "speech.voice.defaultCloud" : "speech.voice.default"),
  );
  defaultVoice.value = "";
  buttons.speechVoice.append(defaultVoice);
  for (const voice of voices) {
    const option = node("option", "", voice.name);
    option.value = voice.id;
    buttons.speechVoice.append(option);
  }
  buttons.speechVoice.value = voices.some((voice) => voice.id === current.voice) ? current.voice : "";
  const rate = Math.round(Math.min(1, Math.max(0, current.rate ?? 0.5)) * 100);
  buttons.speechRate.value = String(rate);
  byId("speech-rate-label").textContent = speechRateLabel(rate / 100);
  const status = byId("speech-status");
  status.textContent = translatedStatus(speechStatusKeys, current.status, "common.disabled");
  status.classList.remove("ready", "waiting", "bad");
  status.classList.toggle("ready", ["ready", "speaking"].includes(current.status));
  status.classList.toggle("bad", current.status === "error");
  const error = byId("speech-error");
  error.hidden = !current.error;
  error.textContent = current.error ?? "";
  buttons.speechTest.disabled = busy || !current.enabled;
  buttons.speechStop.disabled = busy;
  buttons.speechEngine.disabled = busy;
  buttons.speechVoice.disabled = busy || voices.length === 0;
  buttons.speechRate.disabled = busy;
}

function normalizeLiveProvider(value) {
  return liveSettings.normalizeProvider(value);
}

function liveProviderLabel(provider = liveProvider) {
  return i18n.t(liveProviderKeys[provider] ?? liveProviderKeys.gemini_live);
}

function normalizeLiveKeyStatuses(value) {
  return liveSettings.normalizeStatuses(value);
}

function renderLiveNotice(element, notice) {
  element.hidden = !notice;
  if (!notice) {
    element.textContent = "";
    element.className = "result";
    return;
  }
  element.textContent = i18n.t(notice.key, notice.values ?? {});
  element.className = `result ${notice.tone}`;
}

function renderLiveSetup() {
  buttons.liveProviderSelect.value = liveProvider;
  const providerReady = liveProviderState === "ready";
  buttons.liveProviderSelect.disabled = busy || !providerReady;
  byId("live-provider-current").textContent =
    liveProviderState === "checking"
      ? i18n.t("liveSetup.provider.checking")
      : providerReady
        ? i18n.t("liveSetup.provider.current", { provider: liveProviderLabel() })
        : i18n.t("liveSetup.provider.unavailable");
  renderLiveNotice(byId("live-provider-result"), liveProviderNotice);

  const keyReady = liveKeyLoadState === "ready";
  for (const provider of Object.keys(liveKeyViews)) {
    const view = liveKeyViews[provider];
    const configured = liveKeyConfigured[provider];
    const status = !keyReady
      ? liveKeyLoadState
      : configured
        ? "configured"
        : "missing";
    view.state.textContent = i18n.t(liveKeyStatusKeys[status] ?? liveKeyStatusKeys.unavailable);
    view.state.classList.remove("ready", "bad");
    if (keyReady && configured) view.state.classList.add("ready");
    if (!keyReady && liveKeyLoadState === "unavailable") view.state.classList.add("bad");
    view.input.disabled = busy || !keyReady;
    view.save.disabled = busy || !keyReady;
    view.clear.disabled = busy || !keyReady || !configured;
  }
  renderLiveNotice(byId("live-key-result"), liveKeyNotice);
}

function liveKeyErrorKey(error, kind = "save") {
  const message = String(error ?? "").toLowerCase();
  if (message.includes("cannot be empty")) return "liveSetup.key.enter";
  if (message.includes("format is invalid") || message.includes("invalid")) {
    return "liveSetup.error.invalid";
  }
  return kind === "clear" ? "liveSetup.error.clear" : "liveSetup.error.generic";
}

async function refreshLiveProviderSettings() {
  const providerRequest = invoke("live_provider_get")
    .then((value) => {
      const next = normalizeLiveProvider(value);
      if (!next) throw new Error("invalid live provider");
      liveProvider = next;
      liveProviderState = "ready";
    })
    .catch(() => {
      liveProviderState = "unavailable";
    });
  const keyRequest = invoke("live_key_status")
    .then((value) => {
      const next = normalizeLiveKeyStatuses(value);
      if (!next) throw new Error("invalid live key status");
      liveKeyConfigured = next;
      liveKeyLoadState = "ready";
    })
    .catch(() => {
      liveKeyLoadState = "unavailable";
    });
  await Promise.allSettled([providerRequest, keyRequest]);
  renderLiveSetup();
}

function renderTeaching(teaching) {
  const current = teaching ?? { active: false, step: null, position: 0, total: 0 };
  byId("teaching-status").textContent = current.active
    ? i18n.t("overlay.teaching.current", {
        step: current.step ?? current.position,
        position: current.position,
        total: current.total,
      })
    : i18n.t("overlay.teaching.idle");
  buttons.lessonPrevious.disabled = busy || !current.active || current.position <= 1;
  buttons.lessonNext.disabled = busy || !current.active || current.position >= current.total;
}

function connectionHint() {
  const raw = byId("brain-url").value.trim();
  let local = false;
  let host = "";
  try {
    const url = new URL(raw);
    local = ["127.0.0.1", "localhost", "::1"].includes(url.hostname);
    host = url.host;
  } catch {
    local = false;
  }
  const mode = translatedStatus(modeKeys, byId("session-mode").value);
  return local
    ? i18n.t("home.connect.hint.local", { mode })
    : i18n.t("home.connect.hint.custom", { host: host || i18n.t("home.connect.customService"), mode });
}

function updateConnectionHint() {
  byId("connection-hint").textContent = connectionHint();
}

function renderLanguageSetting() {
  const language = i18n.getLanguage();
  const languageName = i18n.t(
    language === "en-US" ? "settings.language.enUS" : "settings.language.zhCN",
  );
  buttons.languageSelect.value = i18n.getMode();
  byId("language-resolved").textContent = i18n.t("settings.language.current", {
    language: languageName,
  });
}

function refreshHistoryForLanguage() {
  if (!historyLoaded || !snapshot?.features?.historyV2) return;
  renderHistoryList();
  if (selectedHistoryId && historyRecords.some((record) => record.id === selectedHistoryId)) {
    selectHistory(selectedHistoryId);
  } else if (historyRecords.length) {
    selectHistory(historyRecords[0].id);
  } else {
    byId("history-detail").replaceChildren(
      historyEmpty(
        i18n.t("history.empty.detailTitle"),
        i18n.t("history.empty.detailBody"),
      ),
    );
  }
}

function refreshLocalizedInterface() {
  i18n.translateDocument(document);
  hideNavTooltip();
  const width = Number.parseFloat(
    getComputedStyle(document.documentElement).getPropertyValue("--sidebar-width"),
  );
  applySidebarWidth(width, false);
  activatePane(document.body.dataset.pane || "home", false);
  renderLanguageSetting();
  renderMagpieModels(buttons.magpieModel.value);
  renderMagpieStatus();
  renderLiveSetup();
  refreshHistoryForLanguage();
  if (snapshot) render(snapshot);
}

function renderMagpieModels(selected = "") {
  const options = magpieModels.length
    ? magpieModels.map((model) => {
        const option = document.createElement("option");
        option.value = model;
        option.textContent = model;
        return option;
      })
    : [new Option(i18n.t("models.modelPlaceholder"), "")];
  buttons.magpieModel.replaceChildren(...options);
  if (magpieModels.includes(selected)) buttons.magpieModel.value = selected;
  buttons.magpieModel.disabled = busy || magpieModels.length === 0;
  buttons.magpieApply.disabled = busy || !buttons.magpieModel.value;
}

function renderMagpieStatus() {
  const result = byId("magpie-result");
  result.className = "result";
  if (magpieStatus.kind === "detecting") {
    result.textContent = i18n.t("models.detecting");
  } else if (magpieStatus.kind === "found") {
    result.textContent = i18n.t("models.found", { count: magpieStatus.count });
    result.classList.add("ok");
  } else if (magpieStatus.kind === "applying") {
    result.textContent = i18n.t("models.applying");
  } else if (magpieStatus.kind === "configured") {
    result.textContent = i18n.t("models.configured", { model: magpieStatus.model });
    result.classList.add("ok");
  } else if (magpieStatus.kind === "error") {
    result.textContent = i18n.t("common.failed", {
      action: magpieStatus.action,
      error: magpieStatus.error,
    });
    result.classList.add("bad");
  } else {
    result.textContent = "";
  }
}

function productPhase(next) {
  const ready = next.trayReady && Boolean(next.webview2Version);
  if (!ready) return { label: i18n.t("common.starting"), tone: "" };
  if (next.consentRequired) return { label: i18n.t("phase.waitingConfirm"), tone: "waiting" };
  if (next.phase === "denied") return { label: i18n.t("phase.shareDenied"), tone: "bad" };
  if (next.sessionError) return { label: i18n.t("phase.connectionError"), tone: "bad" };
  if (next.screenShared) return { label: i18n.t("phase.readyShared"), tone: "ready" };
  return { label: i18n.t("common.ready"), tone: "ready" };
}

function render(next) {
  if (!next || (snapshot && next.revision < snapshot.revision)) return;
  snapshot = next;
  renderPaneAvailability(next.features);
  buttons.magpieDetect.disabled = busy;
  buttons.magpieModel.disabled = busy || magpieModels.length === 0;
  buttons.magpieApply.disabled = busy || !buttons.magpieModel.value;
  const phase = productPhase(next);
  const phaseElement = byId("phase");
  phaseElement.textContent = phase.label;
  phaseElement.classList.toggle("ready", phase.tone === "ready");
  phaseElement.classList.toggle("waiting", phase.tone === "waiting");
  phaseElement.classList.toggle("bad", phase.tone === "bad");
  phaseElement.parentElement.classList.toggle("ready", phase.tone === "ready");
  phaseElement.parentElement.classList.toggle("waiting", phase.tone === "waiting");
  phaseElement.parentElement.classList.toggle("bad", phase.tone === "bad");
  byId("tray").textContent = i18n.t(next.trayReady ? "common.ready" : "common.notReady");
  byId("webview").textContent = next.webview2Version
    ? `WebView2 ${next.webview2Version}`
    : i18n.t("common.missing");
  byId("overlay").textContent = next.overlayReady
    ? next.overlayBackend === "directcomposition-direct2d"
      ? "DirectComposition"
      : i18n.t("system.overlay.fallback")
    : next.features?.richOverlay
      ? i18n.t("common.starting")
      : i18n.t("common.disabled");
  byId("hotkey").textContent = next.hotkeyDown
    ? i18n.t("ptt.recording")
    : i18n.t("system.hotkey.listening", { count: next.hotkeyPresses });
  byId("keys").textContent = next.hotkeyDown ? i18n.t("ptt.listening") : i18n.t("ptt.hold");
  byId("keys").classList.toggle("down", next.hotkeyDown);
  const systemReady =
    next.trayReady &&
    Boolean(next.webview2Version) &&
    (!next.features?.richOverlay || next.overlayReady);
  byId("system-summary").textContent = i18n.t(
    systemReady ? "system.summary.running" : "common.starting",
  );

  const consent = byId("consent");
  if (next.screenShared) {
    consent.textContent = i18n.t("home.consent.granted");
    consent.className = "result ok";
  } else if (next.phase === "denied") {
    consent.textContent = i18n.t("home.consent.denied");
    consent.className = "result bad";
  } else if (next.consentRequired) {
    consent.textContent = i18n.t("home.consent.pending");
    consent.className = "result";
  } else {
    consent.textContent = i18n.t("home.consent.notGranted");
    consent.className = "result";
  }

  buttons.approve.disabled = busy || !next.consentRequired;
  buttons.deny.disabled = busy || !next.consentRequired;
  buttons.request.disabled = busy || next.consentRequired || next.screenShared;
  const wantsDrive = byId("session-mode").value === "drive";
  byId("drive-consent-card").hidden = !wantsDrive;
  const driveConsent = byId("drive-consent");
  if (next.driveConsented) {
    driveConsent.textContent = i18n.t("drive.granted");
    driveConsent.className = "result ok";
  } else if (next.driveConsentRequired) {
    driveConsent.textContent = i18n.t("drive.pending");
    driveConsent.className = "result";
  } else {
    driveConsent.textContent = i18n.t("drive.notGranted");
    driveConsent.className = "result";
  }
  buttons.driveRequest.disabled =
    busy || !next.consented || next.driveConsentRequired || next.driveConsented;
  buttons.driveApprove.disabled = busy || !next.driveConsentRequired;
  buttons.driveDeny.disabled = busy || (!next.driveConsentRequired && !next.driveConsented);
  const historyCard = byId("history-card");
  historyCard.hidden = !next.features?.historyV2;
  const warning = byId("history-warning");
  warning.hidden = !next.historyWarning;
  warning.textContent = next.historyWarning ?? "";
  if (next.features?.historyV2 && !historyLoaded) {
    refreshHistory();
  }
  renderLive(next.live);
  renderSpeech(next.speech);
  renderLiveSetup();
  renderTeaching(next.teaching);
  updateConnectionHint();
  byId("overlay-card").hidden = !next.features?.richOverlay;
  byId("drawing-capture-control").hidden = !next.features?.richOverlay;
  buttons.drawingCapture.checked = Boolean(next.modelSeesDrawings);
  byId("overlay-actions").hidden = !next.features?.richOverlay;
  buttons.overlayClear.disabled = busy;
  buttons.overlayPause.disabled = busy;
  buttons.overlayResume.disabled = busy;
  const sessionState = byId("session-state");
  sessionState.textContent = i18n.t(
    next.connected
      ? "home.connect.connected"
      : next.sessionError
        ? "home.connect.failed"
        : "home.connect.disconnected",
  );
  sessionState.classList.remove("ready", "waiting", "bad");
  sessionState.classList.toggle("online", next.connected);
  sessionState.classList.toggle("ready", next.connected);
  sessionState.classList.toggle("bad", Boolean(next.sessionError));
  const sessionError = byId("session-error");
  sessionError.hidden = !next.sessionError;
  sessionError.textContent = next.sessionError ?? "";
  buttons.sessionConnect.disabled = busy || next.connected;
  buttons.sessionConnect.textContent = i18n.t(
    next.connected ? "home.connect.connected" : "home.connect.connect",
  );
  buttons.taskSubmit.disabled =
    busy || !next.connected || !next.consented || !byId("task-text").value.trim();
  const confirmation = next.pendingConfirm;
  byId("confirm-card").hidden = !confirmation;
  if (confirmation) {
    byId("confirm-summary").textContent = confirmation.summary;
    byId("confirm-countdown").textContent = i18n.t("confirm.countdown", {
      seconds: confirmation.countdownS,
    });
    buttons.confirmApprove.disabled = busy;
    buttons.confirmDeny.disabled = busy;
  }
}

async function refresh() {
  render(await invoke("get_snapshot"));
}

function finishBusy() {
  busy = false;
  const pending = pendingBackendSnapshot;
  pendingBackendSnapshot = undefined;
  render(pending ?? snapshot);
}

async function action(name, command) {
  busy = true;
  render(snapshot);
  try {
    render(await invoke(command));
  } catch (error) {
    const consent = byId("consent");
    consent.textContent = i18n.t("common.failed", { action: name, error });
    consent.className = "result bad";
  } finally {
    finishBusy();
  }
}

buttons.request.addEventListener("click", () =>
  action(i18n.t("home.consent.request"), "request_consent"),
);
buttons.approve.addEventListener("click", () =>
  action(i18n.t("home.consent.allow"), "approve_consent"),
);
buttons.deny.addEventListener("click", () =>
  action(i18n.t("home.consent.deny"), "deny_consent"),
);
buttons.driveRequest.addEventListener("click", () =>
  action(i18n.t("drive.request"), "request_drive_consent"),
);
buttons.driveApprove.addEventListener("click", () =>
  action(i18n.t("drive.allow"), "approve_drive_consent"),
);
buttons.driveDeny.addEventListener("click", () =>
  action(i18n.t("drive.deny"), "deny_drive_consent"),
);
buttons.quit.addEventListener("click", () => invoke("finish_poc", { code: 0 }));
buttons.historyRefresh.addEventListener("click", () => refreshHistory());
buttons.historySearch.addEventListener("input", (event) => {
  clearTimeout(historySearchTimer);
  historySearchTimer = setTimeout(() => refreshHistory(event.target.value), 180);
});
function connectionSettings() {
  return {
    url: byId("brain-url").value.trim(),
    mode: buttons.sessionMode.value,
    private: byId("private-target").value.trim() || null,
  };
}

async function connectFromControls() {
  const settings = connectionSettings();
  await invoke("connect_session", settings);
  appliedSessionMode = settings.mode;
}

function showSessionError(error) {
  byId("session-error").hidden = false;
  byId("session-error").textContent = String(error);
}

async function setLiveEnabled(enabled) {
  let failure = null;
  busy = true;
  render(snapshot);
  try {
    if (enabled) {
      if (!snapshot?.connected) await connectFromControls();
      render(await invoke("live_start"));
    } else {
      render(await invoke("live_stop"));
    }
  } catch (error) {
    failure = error;
  } finally {
    finishBusy();
  }
  if (failure) {
    byId("live-error").textContent = String(failure);
  }
}

async function changeSessionMode() {
  updateConnectionHint();
  if (!snapshot?.connected) {
    render(snapshot);
    return;
  }
  const requestedMode = buttons.sessionMode.value;
  let failure = null;
  busy = true;
  render(snapshot);
  try {
    await connectFromControls();
  } catch (error) {
    failure = error;
    buttons.sessionMode.value = appliedSessionMode;
  } finally {
    finishBusy();
  }
  if (failure) showSessionError(failure);
  else if (requestedMode === "background") byId("session-error").hidden = true;
}

buttons.liveOverlay.addEventListener("change", () =>
  setLiveEnabled(buttons.liveOverlay.checked),
);
buttons.liveConsent.addEventListener("click", () => action(i18n.t("live.consent"), "live_consent"));
buttons.liveStop.addEventListener("click", () => action(i18n.t("live.stop"), "live_stop"));
async function saveSpeechSettings() {
  const current = snapshot?.speech ?? {};
  const settings = {
    enabled: buttons.speechEnabled.checked,
    engine: buttons.speechEngine.value,
    voice: buttons.speechVoice.value || null,
    rate: Number(buttons.speechRate.value) / 100,
  };
  busy = true;
  render(snapshot);
  try {
    render(await invoke("set_speech_settings", { settings }));
  } catch (error) {
    byId("speech-error").hidden = false;
    byId("speech-error").textContent = String(error);
  } finally {
    finishBusy();
  }
}

async function speechAction(name, command) {
  busy = true;
  render(snapshot);
  try {
    render(await invoke(command));
  } catch (error) {
    byId("speech-error").hidden = false;
    byId("speech-error").textContent = i18n.t("common.failed", { action: name, error });
  } finally {
    finishBusy();
  }
}

async function saveSpeechApiKey() {
  const apiKey = buttons.speechApiKey.value;
  buttons.speechApiKey.value = "";
  if (!apiKey.trim()) {
    byId("speech-error").hidden = false;
    byId("speech-error").textContent = i18n.t("speech.error.enterKey");
    return;
  }
  busy = true;
  render(snapshot);
  try {
    render(await invoke("set_speech_api_key", { apiKey }));
  } catch (error) {
    byId("speech-error").hidden = false;
    byId("speech-error").textContent = String(error);
  } finally {
    finishBusy();
  }
}

async function clearSpeechApiKey() {
  busy = true;
  render(snapshot);
  try {
    render(await invoke("clear_speech_api_key"));
  } catch (error) {
    byId("speech-error").hidden = false;
    byId("speech-error").textContent = String(error);
  } finally {
    finishBusy();
  }
}

async function selectLiveProvider() {
  const requested = normalizeLiveProvider(buttons.liveProviderSelect.value);
  if (!requested || requested === liveProvider) {
    renderLiveSetup();
    return;
  }
  const previous = liveProvider;
  liveProviderNotice = null;
  busy = true;
  render(snapshot);
  try {
    const selected = await invoke("select_live_provider", { provider: requested });
    liveProvider = normalizeLiveProvider(selected) ?? requested;
    liveProviderState = "ready";
    liveProviderNotice = {
      key: "liveSetup.provider.saved",
      values: { provider: liveProviderLabel() },
      tone: "ok",
    };
  } catch {
    liveProvider = previous;
    liveProviderNotice = { key: "liveSetup.provider.error", tone: "bad" };
  } finally {
    finishBusy();
  }
}

async function saveLiveKey(provider) {
  const view = liveKeyViews[provider];
  if (!view) return;
  const label = liveProviderLabel(provider);
  const apiKey = view.input.value;
  view.input.value = "";
  liveKeyNotice = null;
  if (!apiKey.trim()) {
    liveKeyNotice = {
      key: "liveSetup.key.enter",
      values: { provider: label },
      tone: "bad",
    };
    renderLiveSetup();
    return;
  }
  const previous = liveKeyConfigured[provider];
  busy = true;
  render(snapshot);
  try {
    await invoke("save_live_key", { provider, apiKey });
    liveKeyConfigured = liveSettings.updateKeyConfigured(liveKeyConfigured, provider, true);
    liveKeyLoadState = "ready";
    liveKeyNotice = {
      key: "liveSetup.key.saved",
      values: { provider: label },
      tone: "ok",
    };
  } catch (error) {
    liveKeyConfigured = liveSettings.updateKeyConfigured(liveKeyConfigured, provider, previous);
    liveKeyNotice = {
      key: liveKeyErrorKey(error),
      values: { provider: label },
      tone: "bad",
    };
  } finally {
    finishBusy();
  }
}

async function clearLiveKey(provider) {
  const view = liveKeyViews[provider];
  if (!view) return;
  const label = liveProviderLabel(provider);
  const previous = liveKeyConfigured[provider];
  liveKeyNotice = null;
  busy = true;
  render(snapshot);
  try {
    await invoke("clear_live_key", { provider });
    liveKeyConfigured = liveSettings.updateKeyConfigured(liveKeyConfigured, provider, false);
    liveKeyNotice = {
      key: "liveSetup.key.cleared",
      values: { provider: label },
      tone: "ok",
    };
  } catch {
    liveKeyConfigured = liveSettings.updateKeyConfigured(liveKeyConfigured, provider, previous);
    liveKeyNotice = {
      key: "liveSetup.error.clear",
      values: { provider: label },
      tone: "bad",
    };
  } finally {
    finishBusy();
  }
}

buttons.speechEnabled.addEventListener("change", saveSpeechSettings);
buttons.speechEngine.addEventListener("change", saveSpeechSettings);
buttons.speechVoice.addEventListener("change", saveSpeechSettings);
buttons.speechRate.addEventListener("input", () => {
  byId("speech-rate-label").textContent = speechRateLabel(Number(buttons.speechRate.value) / 100);
});
buttons.speechRate.addEventListener("change", saveSpeechSettings);
buttons.speechKeySave.addEventListener("click", saveSpeechApiKey);
buttons.speechKeyClear.addEventListener("click", clearSpeechApiKey);
buttons.liveProviderSelect.addEventListener("change", selectLiveProvider);
for (const [provider, view] of Object.entries(liveKeyViews)) {
  view.save.addEventListener("click", () => saveLiveKey(provider));
  view.clear.addEventListener("click", () => clearLiveKey(provider));
}
buttons.speechTest.addEventListener("click", () =>
  speechAction(i18n.t("speech.test"), "speech_test"),
);
buttons.speechStop.addEventListener("click", () =>
  speechAction(i18n.t("speech.stop"), "speech_stop"),
);
buttons.sessionMode.addEventListener("change", () => changeSessionMode());
byId("brain-url").addEventListener("input", updateConnectionHint);
buttons.sessionConnect.addEventListener("click", async () => {
  let failure = null;
  busy = true;
  render(snapshot);
  try {
    await connectFromControls();
  } catch (error) {
    failure = error;
  } finally {
    finishBusy();
  }
  if (failure) showSessionError(failure);
});
buttons.taskSubmit.addEventListener("click", async () => {
  const input = byId("task-text");
  const text = input.value.trim();
  if (!text) return;
  busy = true;
  render(snapshot);
  try {
    await invoke("submit_text", { text });
    input.value = "";
  } catch (error) {
    byId("session-error").hidden = false;
    byId("session-error").textContent = String(error);
  } finally {
    finishBusy();
  }
});
byId("task-text").addEventListener("input", () => render(snapshot));
for (const [id, approved] of [[buttons.confirmApprove, true], [buttons.confirmDeny, false]]) {
  id.addEventListener("click", async () => {
    const confirmation = snapshot.pendingConfirm;
    if (!confirmation) return;
    busy = true;
    render(snapshot);
    try {
      await invoke("confirm_task", { id: confirmation.id, approved });
    } finally {
      finishBusy();
    }
  });
}
buttons.drawingCapture.addEventListener("change", async (event) => {
  try {
    const current = await invoke("set_model_sees_drawings", { visible: event.target.checked });
    render(current);
  } catch (error) {
    event.target.checked = !event.target.checked;
    byId("session-error").hidden = false;
    byId("session-error").textContent = String(error);
  }
});
async function overlayAction(command, args) {
  busy = true;
  render(snapshot);
  try {
    render(await invoke(command, args));
  } catch (error) {
    byId("live-error").textContent = String(error);
  } finally {
    finishBusy();
  }
}
buttons.overlayClear.addEventListener("click", () => overlayAction("clear_overlay", {}));
buttons.overlayPause.addEventListener("click", () => overlayAction("pause_overlay", { paused: true }));
buttons.overlayResume.addEventListener("click", () => overlayAction("pause_overlay", { paused: false }));
buttons.lessonPrevious.addEventListener("click", () => lessonAction("lesson_previous"));
buttons.lessonNext.addEventListener("click", () => lessonAction("lesson_next"));
buttons.overlaySave.addEventListener("click", () =>
  annotationAction(i18n.t("overlay.saved.save"), "save_overlay_annotations", (count) =>
    i18n.t("overlay.saved.saved", { count }),
  ),
);
buttons.overlayRestore.addEventListener("click", () =>
  annotationAction(i18n.t("overlay.saved.restore"), "restore_overlay_annotations", (count) =>
    count > 0
      ? i18n.t("overlay.saved.restored", { count })
      : i18n.t("overlay.saved.outOfRange"),
  ),
);
buttons.overlayDeleteSaved.addEventListener("click", () =>
  annotationAction(i18n.t("overlay.saved.delete"), "clear_saved_overlay_annotations", (cleared) =>
    i18n.t(cleared ? "overlay.saved.deleted" : "overlay.saved.none"),
  ),
);

async function detectMagpie() {
  busy = true;
  magpieStatus = { kind: "detecting" };
  render(snapshot);
  renderMagpieStatus();
  try {
    const result = await invoke("magpie_models", {
      gateway: buttons.magpieGateway.value.trim(),
    });
    magpieModels = Array.isArray(result.models) ? result.models : [];
    renderMagpieModels(magpieModels[0] ?? "");
    magpieStatus = { kind: "found", count: magpieModels.length };
  } catch (error) {
    magpieModels = [];
    renderMagpieModels();
    magpieStatus = {
      kind: "error",
      action: i18n.t("models.detect"),
      error: String(error),
    };
  } finally {
    busy = false;
    render(snapshot);
    renderMagpieStatus();
  }
}

async function applyMagpie() {
  const model = buttons.magpieModel.value;
  if (!model) return;
  busy = true;
  magpieStatus = { kind: "applying" };
  render(snapshot);
  renderMagpieStatus();
  try {
    const result = await invoke("configure_magpie", {
      gateway: buttons.magpieGateway.value.trim(),
      model,
    });
    magpieStatus = { kind: "configured", model: result.model };
  } catch (error) {
    magpieStatus = {
      kind: "error",
      action: i18n.t("models.apply"),
      error: String(error),
    };
  } finally {
    busy = false;
    render(snapshot);
    renderMagpieStatus();
  }
}

async function lessonAction(command) {
  busy = true;
  render(snapshot);
  try {
    await invoke(command);
  } catch (error) {
    const result = byId("overlay-save-result");
    result.textContent = i18n.t("overlay.teaching.failed", { error });
    result.className = "result bad";
  } finally {
    finishBusy();
  }
}

async function annotationAction(name, command, describe) {
  busy = true;
  render(snapshot);
  const result = byId("overlay-save-result");
  try {
    result.textContent = describe(await invoke(command));
    result.className = "result ok";
  } catch (error) {
    result.textContent = i18n.t("common.failed", { action: name, error });
    result.className = "result bad";
  } finally {
    finishBusy();
  }
}

buttons.languageSelect.addEventListener("change", () => {
  i18n.setLocale(buttons.languageSelect.value);
});
buttons.magpieDetect.addEventListener("click", detectMagpie);
buttons.magpieApply.addEventListener("click", applyMagpie);
buttons.magpieModel.addEventListener("change", () => render(snapshot));
buttons.magpieGateway.addEventListener("input", () => {
  magpieModels = [];
  magpieStatus = { kind: "idle" };
  renderMagpieModels();
  renderMagpieStatus();
  if (snapshot) render(snapshot);
});
i18n.subscribe(() => refreshLocalizedInterface());
window.addEventListener("languagechange", () => {
  if (i18n.getMode() === "system") {
    i18n.setLocale("system", {
      preferredLocales: [...(navigator.languages ?? [navigator.language])],
      persist: false,
    });
  }
});

paneButtons.forEach((button) => {
  button.addEventListener("mouseenter", () => showNavTooltip(button));
  button.addEventListener("mouseleave", hideNavTooltip);
  button.addEventListener("focus", () => showNavTooltip(button));
  button.addEventListener("blur", hideNavTooltip);
  button.addEventListener("click", () => {
    hideNavTooltip();
    activatePane(button.dataset.pane);
  });
});
i18n.translateDocument(document);
renderLanguageSetting();
renderMagpieModels();
updateConnectionHint();
initializeSidebarControls();
try {
  activatePane(localStorage.getItem("freefall-pane") || "home", false);
} catch {
  activatePane("home", false);
}

async function sleep(milliseconds) {
  await new Promise((resolve) => setTimeout(resolve, milliseconds));
}

async function report(name, passed, detail) {
  await invoke("poc_report", { name, passed, detail });
  if (!passed) {
    throw new Error(`${name}: ${detail}`);
  }
}

async function waitFor(predicate, timeoutMilliseconds) {
  const deadline = Date.now() + timeoutMilliseconds;
  while (Date.now() < deadline) {
    const current = await invoke("get_snapshot");
    render(current);
    if (predicate(current)) {
      return current;
    }
    await sleep(40);
  }
  throw new Error("timed out waiting for shell event");
}

async function subscribeBackendEvent(handler) {
  const publicEvents = window.__TAURI__?.event;
  if (publicEvents?.listen) {
    return publicEvents.listen("freefall-backend-event", handler);
  }
  const internals = window.__TAURI_INTERNALS__;
  if (!internals?.transformCallback) {
    throw new Error("Tauri event API is unavailable");
  }
  const callback = internals.transformCallback(handler);
  const eventId = await invoke("plugin:event|listen", {
    event: "freefall-backend-event",
    target: { kind: "Any" },
    handler: callback,
  });
  return async () => {
    internals.unregisterCallback?.(callback);
    await invoke("plugin:event|unlisten", {
      event: "freefall-backend-event",
      eventId,
    });
  };
}

async function selfTest() {
  try {
    let current = await waitFor((value) => value.trayReady && value.overlayReady, 5000);
    await report("runtime", current.webview2Version && current.trayReady && current.overlayReady,
      `webview2=${current.webview2Version}; tray=${current.trayReady}; overlay=${current.overlayReady}`);

    const originalLanguageMode = i18n.getMode();
    const taskInput = byId("task-text");
    const originalTask = taskInput.value;
    taskInput.value = "keep this task";
    i18n.setLocale("en-US");
    const switchedMode = i18n.getMode();
    const englishSwitch =
      document.documentElement.lang === "en-US" &&
      document.querySelector('.nav-item[data-pane="home"]')?.dataset.tip?.startsWith("Home:") &&
      document.querySelector(".details-expand")?.textContent === "Expand" &&
      document.querySelector(".details-collapse")?.textContent === "Collapse" &&
      buttons.languageSelect.value === "en-US" &&
      byId("speech-status").textContent === "Off" &&
      byId("tray").textContent === "Ready" &&
      taskInput.value === "keep this task";
    i18n.setLocale(originalLanguageMode);
    taskInput.value = originalTask;
    await report("i18n_switch", englishSwitch,
      `document=${document.documentElement.lang}; switched_mode=${switchedMode}; task_preserved=${taskInput.value === originalTask}`);

    if (current.features?.richOverlay) {
      await invoke("pause_overlay", { paused: true });
      await invoke("pause_overlay", { paused: false });
      current = await invoke("clear_overlay");
      await report("overlay_actions", current.features.richOverlay && current.overlayReady,
        `backend=${current.overlayBackend}; pause=ok; resume=ok; clear=ok`);
    }

    if (current.features?.historyV2) {
      const records = await invoke("history_list", { query: "" });
      await report("history_ipc", Array.isArray(records),
        `records=${Array.isArray(records) ? records.length : "invalid"}`);
    }

    current = await invoke("request_consent");
    render(current);
    const eventDeadline = Date.now() + 1000;
    while (!backendEvents.lastKind && Date.now() < eventDeadline) await sleep(20);
    await report("event_bridge", backendEvents.mode === "event" && Boolean(backendEvents.lastKind),
      `mode=${backendEvents.mode}; last=${backendEvents.lastKind ?? "none"}; error=${backendEvents.error ?? "none"}`);
    await report("consent_gate_before_approval",
      current.consentRequired && !current.screenShared && !current.consented,
      `phase=${current.phase}; screen_shared=${current.screenShared}`);

    current = await invoke("approve_consent");
    render(current);
    await report("consent_gate_after_approval", current.consented && current.screenShared,
      `phase=${current.phase}; screen_shared=${current.screenShared}`);

    current = await waitFor((value) => value.hotkeyPresses > 0 && !value.hotkeyDown, 12000);
    await report("hotkey_background_capture", current.hotkeyPresses > 0,
      `presses=${current.hotkeyPresses}; down=${current.hotkeyDown}`);

    await report("self_test", true, "tray, overlay, ipc, consent and hotkey passed");
    await invoke("finish_poc", { code: 0 });
  } catch (error) {
    await invoke("poc_report", { name: "self_test", passed: false, detail: String(error) });
    await invoke("finish_poc", { code: 1 });
  }
}

async function start() {
  let subscribed = false;
  try {
    const unlisten = await subscribeBackendEvent((event) => {
      backendEvents.mode = "event";
      backendEvents.lastKind = event.payload.kind;
      if (event.payload?.protocolVersion !== snapshot?.protocolVersion) return;
      if (
        !["live_transcript", "live_activity", "hotkey", "speech", "speech_status"].includes(
          event.payload.kind,
        )
      ) {
        clearTimeout(historyEventTimer);
        historyEventTimer = setTimeout(() => refreshHistory(), 180);
      }
      const next = event.payload.snapshot;
      if (busy) {
        if (!pendingBackendSnapshot || next.revision > pendingBackendSnapshot.revision) {
          pendingBackendSnapshot = next;
        }
        return;
      }
      render(next);
    });
    window.addEventListener("beforeunload", () => unlisten(), { once: true });
    backendEvents.mode = "subscribed";
    subscribed = true;
  } catch (error) {
    backendEvents.mode = "polling";
    backendEvents.error = String(error);
  }
  await refresh();
  await refreshLiveProviderSettings();
  await invoke("poc_report", {
    name: "ui_ready",
    passed: true,
    detail: "initial-snapshot-rendered",
  }).catch(() => {});
  if (!subscribed) {
    const timer = setInterval(async () => {
      if (!busy) {
        try {
          await refresh();
        } catch {
          clearInterval(timer);
        }
      }
    }, 500);
  }
  if (new URLSearchParams(location.search).get("autotest") === "1") {
    await selfTest();
  }
}

start();
