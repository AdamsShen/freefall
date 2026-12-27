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
  permissions: ["pane.app", "pane.permissions"],
  system: ["pane.app", "pane.system"],
};
const buttons = {
  approve: byId("approve"),
  deny: byId("deny"),
  homePermissionsOpen: byId("home-permissions-open"),
  quit: byId("quit"),
  historyRefresh: byId("history-refresh"),
  historySearch: byId("history-search"),
  liveOverlay: byId("live-overlay-toggle"),
  liveConsent: byId("live-consent"),
  liveStop: byId("live-stop"),
  permissionScreen: byId("permission-screen"),
  permissionMicrophone: byId("permission-microphone"),
  permissionDrive: byId("permission-drive"),
  permissionLive: byId("permission-live"),
  permissionsSave: byId("permissions-save"),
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
  sttEngine: byId("stt-engine"),
  sttLanguage: byId("stt-language"),
  sttLocalModel: byId("stt-local-model"),
  sttSave: byId("stt-save"),
  sttApiKey: byId("stt-api-key"),
  sttKeySave: byId("stt-key-save"),
  sttKeyClear: byId("stt-key-clear"),
  microphoneSelect: byId("microphone-select"),
  microphoneRefresh: byId("microphone-refresh"),
  liveProviderSelect: byId("live-provider-select"),
  planningProviderSelect: byId("planning-provider-select"),
  planningModelName: byId("planning-model-name"),
  planningModelSave: byId("planning-model-save"),
  planningReadinessCheck: byId("planning-readiness-check"),
  planningReadinessAction: byId("planning-readiness-action"),
  sessionConnect: byId("session-connect"),
  taskSubmit: byId("task-submit"),
  sessionRecoverySystem: byId("session-recovery-system"),
  sessionRecoveryReconnect: byId("session-recovery-reconnect"),
  providerHealthSettings: byId("provider-health-settings"),
  providerHealthRetry: byId("provider-health-retry"),
  homeStop: byId("home-stop"),
  answerDismiss: byId("answer-dismiss"),
  answerCopy: byId("answer-copy"),
  answerInsert: byId("answer-insert"),
  answerInsertApp: byId("answer-insert-app"),
  recentSeeAll: byId("recent-see-all"),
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
  shortcutTalk: byId("shortcut-talk"),
  shortcutStop: byId("shortcut-stop"),
  shortcutOpen: byId("shortcut-open"),
  shortcutSave: byId("shortcut-save"),
  shortcutReset: byId("shortcut-reset"),
  brainAutoStart: byId("brain-auto-start"),
  brainRestart: byId("brain-restart"),
  minimizeToOrb: byId("minimize-to-orb"),
  startupRegistrationEnabled: byId("startup-registration-enabled"),
  safetyConfirmRisky: byId("safety-confirm-risky"),
  safetyCountdown: byId("safety-countdown"),
  safetySave: byId("safety-save"),
  safetyPointerTolerance: byId("safety-pointer-tolerance"),
  ollamaLifecycle: byId("planning-ollama-lifecycle"),
  ollamaVisionModel: byId("planning-ollama-vision-model"),
  ollamaStart: byId("planning-ollama-start"),
  ollamaPull: byId("planning-ollama-pull"),
  ollamaCancel: byId("planning-ollama-cancel"),
  chatGptRow: byId("planning-chatgpt-row"),
  chatGptState: byId("planning-chatgpt-state"),
  chatGptCheck: byId("planning-chatgpt-check"),
  chatGptLogin: byId("planning-chatgpt-login"),
  chatGptCancel: byId("planning-chatgpt-cancel"),
  updateDailyCheck: byId("update-daily-check"),
  updateCheck: byId("update-check"),
  updateDownload: byId("update-download"),
  updateInstall: byId("update-install"),
  updateRollback: byId("update-rollback"),
  onboardingDemoTask: byId("onboarding-demo-task"),
  onboardingInstantDemoTask: byId("onboarding-instant-demo-task"),
  capabilityRecheck: byId("capability-recheck"),
  memoryEnabled: byId("memory-enabled"),
  memoryClear: byId("memory-clear"),
  appNotesEnabled: byId("app-notes-enabled"),
  appNoteApp: byId("app-note-app"),
  appNoteText: byId("app-note-text"),
  appNoteAdd: byId("app-note-add"),
  appNotesClear: byId("app-notes-clear"),
  magpieGateway: byId("magpie-gateway"),
  magpieModel: byId("magpie-model"),
  magpieDetect: byId("magpie-detect"),
  magpieApply: byId("magpie-apply"),
  diagnosticCopy: byId("diagnostic-copy"),
  privacyHome: byId("privacy-open-home"),
  privacyTeaching: byId("privacy-open-teaching"),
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
const planningKeyViews = {
  openrouter: {
    input: byId("planning-key-openrouter"),
    save: byId("planning-key-save-openrouter"),
    clear: byId("planning-key-clear-openrouter"),
    state: byId("planning-key-state-openrouter"),
  },
  openai: {
    input: byId("planning-key-openai"),
    save: byId("planning-key-save-openai"),
    clear: byId("planning-key-clear-openai"),
    state: byId("planning-key-state-openai"),
  },
  anthropic: {
    input: byId("planning-key-anthropic"),
    save: byId("planning-key-save-anthropic"),
    clear: byId("planning-key-clear-anthropic"),
    state: byId("planning-key-state-anthropic"),
  },
  gemini: {
    input: byId("planning-key-gemini"),
    save: byId("planning-key-save-gemini"),
    clear: byId("planning-key-clear-gemini"),
    state: byId("planning-key-state-gemini"),
  },
  deepseek: {
    input: byId("planning-key-deepseek"),
    save: byId("planning-key-save-deepseek"),
    clear: byId("planning-key-clear-deepseek"),
    state: byId("planning-key-state-deepseek"),
  },
};
const onboardingOrder = ["welcome", "share", "permissions", "voice", "practice"];
const onboardingUi = {
  backdrop: byId("onboarding"),
  stepLabel: byId("onboarding-step-label"),
  progress: byId("onboarding-progress"),
  panels: [...document.querySelectorAll("[data-onboarding-step]")],
  close: byId("onboarding-close"),
  back: byId("onboarding-back"),
  next: byId("onboarding-next"),
  finish: byId("onboarding-finish"),
  allow: byId("onboarding-consent-allow"),
  deny: byId("onboarding-consent-deny"),
  consentStatus: byId("onboarding-consent-status"),
  recipients: byId("onboarding-recipients"),
  disclosureStatus: byId("onboarding-disclosure-status"),
  tray: byId("onboarding-tray"),
  webview: byId("onboarding-webview"),
  overlay: byId("onboarding-overlay"),
  shortcuts: byId("onboarding-shortcuts"),
  recheck: byId("onboarding-recheck"),
  permissionGate: byId("onboarding-permission-gate"),
  talkShortcut: byId("onboarding-talk-shortcut"),
  replay: byId("onboarding-run"),
};

let snapshot;
let busy = false;
let renderedConfirmId = null;
let appliedSessionMode = "dry-run";
let requestedSessionMode = null;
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
let planningModelStatus = null;
let planningModelLoadState = "checking";
let planningDraft = { provider: "openrouter", model: "" };
let planningModelNotice = null;
let planningReadiness = null;
let planningReadinessFor = "";
let planningReadinessLoadState = "idle";
let planningReadinessRequest = 0;
let renderedAnswer;
let currentWorkError = null;
let lastSubmittedTask = null;
let lastRetriedProviderSequence = 0;
let shortcutSettingsLoaded = false;
let brainSettingsLoaded = false;
let brainAutoStart = true;
let brainAutoNotice = null;
let brainRuntimeStatus = { state: "checking", running: null, canRestart: false };
let brainRuntimeLoaded = false;
let brainRuntimeError = null;
let brainRuntimeNotice = null;
let brainRestartBusy = false;
let brainRuntimeRequest = 0;
let brainRuntimeRefreshTimer = null;
let startupRegistrationLoaded = false;
let startupRegistration = { enabled: false, registered: false, needsRepair: false };
let startupRegistrationNotice = null;
let aboutVersion = "";
let aboutVersionLoaded = false;
let diagnosticBusy = false;
let diagnosticNotice = null;
let privacyPolicy = null;
let privacyPolicyLoaded = false;
let privacyPolicyFailed = false;
let capabilityReadiness = null;
let capabilityBusy = false;
let capabilityNotice = null;
let safetySettingsLoaded = false;
let safetyDraft = { confirmRisky: true, countdownS: 3 };
let safetyNotice = null;
let pointerTolerance = "standard";
let pointerToleranceLoaded = false;
let ollamaStatus = null;
let ollamaNotice = null;
let chatGptStatus = null;
let chatGptNotice = null;
let updateState = null;
let updateNotice = null;
let demoNotice = null;
let contentSettingsLoaded = false;
let contentSettings = { memoryEnabled: true, appNotesEnabled: true };
let memoryState = {
  enabled: true,
  contents: { tasks: [], preferences: [] },
  context: "",
  warning: null,
};
let memoryNotice = null;
let appNotesState = { enabled: true, apps: {} };
let appNotesNotice = null;
let handledCommandBoxRequest = 0;
let microphoneState = {
  state: "loading",
  devices: [],
  selectedId: null,
  effectiveId: null,
  status: { state: "system_default" },
};
let microphoneNotice = null;
let permissionsNotice = null;
let permissionsDraft = null;
let sttSettingsStatus = null;
let sttSettingsNotice = null;
let localSpeechPollTimer = null;
let localSpeechPollBusy = false;
let onboardingStatus = { completed: false, step: "welcome" };
let onboardingVisible = false;
let onboardingNotice = null;
const backendEvents = { mode: "starting", lastKind: null, error: null };
const DEFAULT_SHORTCUTS = {
  talk: "ctrl+shift+space",
  stop: null,
  open: "ctrl+alt+space",
};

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
const disclosureRecipientKeys = {
  "planner:openrouter": "disclosure.recipient.planner.openrouter",
  "planner:anthropic": "disclosure.recipient.planner.anthropic",
  "planner:openai": "disclosure.recipient.planner.openai",
  "planner:google": "disclosure.recipient.planner.google",
  "planner:deepseek": "disclosure.recipient.planner.deepseek",
  "planner:alibaba": "disclosure.recipient.planner.alibaba",
  "planner:local": "disclosure.recipient.planner.local",
  "planner:magpie": "disclosure.recipient.planner.magpie",
  "planner:demo": "disclosure.recipient.planner.demo",
  "planner:other-vendor": "disclosure.recipient.planner.other-vendor",
  "live:google": "disclosure.recipient.live.google",
  "live:openai": "disclosure.recipient.live.openai",
  "live:alibaba": "disclosure.recipient.live.alibaba",
  "speech:openai": "disclosure.recipient.speech.openai",
  "stt:openai": "disclosure.recipient.stt.openai",
  "stt:google": "disclosure.recipient.stt.google",
  "stt:deepseek": "disclosure.recipient.stt.deepseek",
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
  if (name === "system") {
    void refreshPrivacyPolicy();
    void refreshCapabilityReadiness();
    void refreshBrainRuntimeStatus();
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

function renderRecentTasks() {
  const card = byId("recent-card");
  card.hidden = !snapshot?.features?.historyV2;
  if (card.hidden) return;
  const list = byId("recent-list");
  list.replaceChildren();
  if (!historyLoaded) {
    list.append(node("p", "muted", i18n.t("recent.loading")));
    return;
  }
  if (!historyRecords.length) {
    list.append(node("p", "muted", i18n.t("recent.empty")));
    return;
  }
  for (const record of historyRecords.slice(0, 3)) {
    const button = node("button", "recent-task");
    button.type = "button";
    button.append(
      node("strong", "", record.title?.trim() || i18n.t("history.untitled")),
      node(
        "span",
        "",
        `${translatedStatus(historyStateKeys, record.state, "history.state.failed")} · ${formatDuration(record.durationMs)}`,
      ),
    );
    button.addEventListener("click", () => {
      selectHistory(record.id);
      activatePane("history");
    });
    list.append(button);
  }
}

function livePhaseActive(phase) {
  return ["awaiting_consent", "starting", "on", "silent_observing", "interrupted", "stopping"].includes(
    phase,
  );
}

function activeTaskState(task) {
  return task && ["active", "queued"].includes(task.state);
}

const providerHealthKinds = new Set([
  "missingKey",
  "invalidKey",
  "quotaExhausted",
  "rateLimited",
  "modelUnavailable",
  "serviceUnavailable",
  "network",
]);

function renderProviderHealth(next) {
  const card = byId("provider-health");
  const health = next.providerHealth;
  card.hidden = !health;
  if (!health) return;
  const kind = providerHealthKinds.has(health.kind) ? health.kind : "unknown";
  byId("provider-health-title").textContent = i18n.t(`providerHealth.title.${kind}`);
  byId("provider-health-guidance").textContent = i18n.t(`providerHealth.guidance.${kind}`);
  const canRetryText = Boolean(health.retryable && lastSubmittedTask);
  buttons.providerHealthRetry.hidden = !canRetryText;
  buttons.providerHealthRetry.disabled =
    busy ||
    !health.retryable ||
    !canRetryText ||
    health.sequence <= lastRetriedProviderSequence ||
    !next.connected ||
    !next.consented ||
    activeTaskState(next.currentTask) ||
    livePhaseActive(next.live?.phase);
  buttons.providerHealthSettings.hidden = !health.canOpenSettings;
  buttons.providerHealthSettings.disabled = busy;
}

function renderCurrentWork(next) {
  const card = byId("current-work-card");
  const task = next.currentTask;
  const taskActive = activeTaskState(task);
  const confirming = Boolean(next.pendingConfirm);
  const liveActive = livePhaseActive(next.live?.phase);
  const speaking = next.speech?.status === "speaking";
  const active = taskActive || confirming || liveActive || speaking;
  card.hidden = !active;
  currentWorkError = active ? currentWorkError : null;
  if (!active) return;

  const title = byId("current-work-title");
  const notes = byId("current-work-notes");
  const state = byId("current-work-state");
  if (task?.title?.trim()) {
    title.textContent = task.title.trim();
  } else if (confirming) {
    title.textContent = i18n.t("currentWork.waitingConfirm");
  } else if (liveActive) {
    title.textContent = i18n.t("currentWork.liveOnly");
  } else {
    title.textContent = i18n.t("currentWork.speechOnly");
  }

  if (task?.notes?.length) {
    notes.textContent = task.notes.slice(-3).join(" · ");
  } else if (next.pendingConfirm?.summary) {
    notes.textContent = next.pendingConfirm.summary;
  } else {
    notes.textContent = i18n.t("currentWork.waiting");
  }

  let stateLabel;
  state.classList.remove("ready", "waiting", "bad");
  if (confirming) {
    stateLabel = i18n.t("currentWork.waitingConfirm");
    state.classList.add("waiting");
  } else if (task) {
    stateLabel = translatedStatus(historyStateKeys, task.state, "history.state.failed");
    if (["done"].includes(task.state)) state.classList.add("ready");
    else if (["active", "queued"].includes(task.state)) state.classList.add("waiting");
    else state.classList.add("bad");
  } else if (liveActive) {
    stateLabel = translatedStatus(livePhaseKeys, next.live.phase, "live.phase.off");
    state.classList.add(
      ["on", "silent_observing"].includes(next.live.phase) ? "ready" : "waiting",
    );
  } else {
    stateLabel = translatedStatus(speechStatusKeys, next.speech?.status, "speech.status.disabled");
    state.classList.add("waiting");
  }
  state.textContent = stateLabel;

  const pttHint = byId("ptt-model-hint");
  if (pttHint) {
    const sttOff = sttSettingsStatus?.settings?.mode === "off";
    const microphoneOn = Boolean(next.permissions?.microphone);
    pttHint.hidden = !(microphoneOn && sttOff);
    pttHint.textContent = pttHint.hidden ? "" : i18n.t("stt.status.pttBlocked");
  }

  const elapsed = byId("current-work-elapsed");
  if (task?.startedAtMs != null) {
    const end = task.endedAtMs ?? Date.now();
    const duration = Math.max(0, end - task.startedAtMs);
    elapsed.textContent = i18n.t(
      taskActive ? "currentWork.elapsedRunning" : "currentWork.elapsed",
      { duration: formatDuration(duration) },
    );
  } else {
    elapsed.textContent = "";
  }

  buttons.homeStop.disabled = busy || next.live?.phase === "stopping";
  buttons.homeStop.textContent = i18n.t(
    next.live?.phase === "stopping" ? "currentWork.stopping" : "currentWork.stop",
  );
  const result = byId("current-work-result");
  result.hidden = !currentWorkError;
  result.textContent = currentWorkError ?? "";
}

function renderCurrentAnswer(next) {
  const answer = next.currentAnswer;
  const card = byId("current-answer-card");
  card.hidden = !answer;
  if (!answer) return;
  byId("current-answer-text").textContent = answer;
  if (renderedAnswer !== answer) {
    renderedAnswer = answer;
    byId("current-answer-result").hidden = true;
    byId("current-answer-result").textContent = "";
  }
  buttons.answerDismiss.disabled = busy;
  buttons.answerCopy.disabled = busy;
  const insertUnavailable =
    busy ||
    !next.connected ||
    !next.consented ||
    Boolean(next.pendingConfirm) ||
    activeTaskState(next.currentTask);
  buttons.answerInsert.disabled = insertUnavailable;
  buttons.answerInsertApp.disabled = insertUnavailable || next.answerInsert === "inserting";
  const appResult = byId("current-answer-app-result");
  const insertNote = {
    inserting: ["", "answer.inserting"],
    inserted: ["ok", "answer.insertedToApp"],
    planned: ["ok", "answer.insertPlanned"],
    failed: ["bad", "answer.insertFailed"],
  }[next.answerInsert];
  appResult.hidden = !insertNote;
  if (insertNote) {
    appResult.className = `result ${insertNote[0]}`.trim();
    appResult.textContent = i18n.t(insertNote[1]);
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
    renderRecentTasks();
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
    const recent = byId("recent-list");
    recent.replaceChildren(node("p", "notice", i18n.t("recent.unavailable", { error })));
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
  if (status.startsWith("microphone_fallback:")) return i18n.t("microphone.audio.fallback");
  if (status.startsWith("microphone_restored:")) return i18n.t("microphone.audio.restored");
  if (status.startsWith("microphone_selected:")) return i18n.t("microphone.audio.selected");
  if (status.startsWith("microphone_reopen_failed:")) return i18n.t("microphone.audio.reopenFailed");
  if (status.toLowerCase().includes("active")) return i18n.t("live.audio.ready");
  return status;
}

function normalizeMicrophoneSnapshot(value) {
  if (!value || !Array.isArray(value.devices) || !value.status?.state) {
    throw new Error("invalid microphone settings");
  }
  const devices = value.devices
    .filter((device) => device && typeof device.id === "string" && typeof device.name === "string")
    .map((device) => ({
      id: device.id,
      name: device.name,
      isDefault: Boolean(device.isDefault),
    }));
  const status = value.status;
  if (!["system_default", "selected", "fallback_to_default"].includes(status.state)) {
    throw new Error("invalid microphone status");
  }
  return {
    state: "ready",
    devices,
    selectedId: typeof value.selectedId === "string" ? value.selectedId : null,
    effectiveId: typeof value.effectiveId === "string" ? value.effectiveId : null,
    status,
  };
}

function microphoneDeviceName(id) {
  return microphoneState.devices.find((device) => device.id === id)?.name ?? null;
}

function renderMicrophoneSettings() {
  const select = buttons.microphoneSelect;
  select.replaceChildren(
    new Option(i18n.t("microphone.systemDefault"), ""),
  );
  for (const device of microphoneState.devices) {
    const suffix = device.isDefault ? ` · ${i18n.t("microphone.defaultBadge")}` : "";
    const option = new Option(`${device.name}${suffix}`, device.id);
    select.append(option);
  }
  const savedMissing =
    microphoneState.selectedId &&
    !microphoneState.devices.some((device) => device.id === microphoneState.selectedId);
  if (savedMissing) {
    select.append(new Option(i18n.t("microphone.missingSaved"), microphoneState.selectedId));
  }
  select.value = microphoneState.selectedId ?? "";
  select.disabled = busy || microphoneState.state === "loading";
  buttons.microphoneRefresh.disabled = busy || microphoneState.state === "loading";

  const effective = microphoneState.effectiveId
    ? microphoneDeviceName(microphoneState.effectiveId)
    : null;
  const effectiveElement = byId("microphone-effective");
  if (microphoneState.state === "loading") {
    effectiveElement.textContent = i18n.t("microphone.loading");
  } else if (microphoneState.status.state === "fallback_to_default") {
    effectiveElement.textContent = effective
      ? i18n.t("microphone.effective.fallback", { device: effective })
      : i18n.t("microphone.effective.none");
  } else if (microphoneState.status.state === "selected" && effective) {
    effectiveElement.textContent = i18n.t("microphone.effective.selected", { device: effective });
  } else if (effective) {
    effectiveElement.textContent = i18n.t("microphone.effective.systemDefault", { device: effective });
  } else {
    effectiveElement.textContent = i18n.t("microphone.effective.none");
  }

  const result = byId("microphone-result");
  result.className = "result";
  result.hidden = !microphoneNotice;
  result.textContent = microphoneNotice
    ? i18n.t(microphoneNotice.key, microphoneNotice.values ?? {})
    : "";
  if (microphoneNotice) result.classList.add(microphoneNotice.tone);
}

async function refreshMicrophoneSettings() {
  try {
    microphoneState = normalizeMicrophoneSnapshot(await invoke("microphone_settings_get"));
    microphoneNotice = null;
  } catch (error) {
    microphoneState = {
      state: "unavailable",
      devices: [],
      selectedId: null,
      effectiveId: null,
      status: { state: "system_default" },
    };
    microphoneNotice = {
      tone: "bad",
      key: "microphone.unavailable",
      values: { error: String(error) },
    };
  }
  renderMicrophoneSettings();
}

async function saveMicrophoneSelection(deviceId) {
  busy = true;
  microphoneNotice = null;
  render(snapshot);
  try {
    microphoneState = normalizeMicrophoneSnapshot(
      await invoke("save_microphone_selection", {
        deviceId: deviceId || null,
      }),
    );
    microphoneNotice = { tone: "ok", key: "microphone.saved" };
  } catch (error) {
    try {
      microphoneState = normalizeMicrophoneSnapshot(await invoke("microphone_settings_get"));
    } catch {}
    microphoneNotice = {
      tone: "bad",
      key: "microphone.saveFailed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderMicrophoneSettings();
  }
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

function planningProvider(id) {
  return planningModelStatus?.providers?.find((provider) => provider.id === id) ?? null;
}

function planningProviderLabel(id) {
  return i18n.t(`planningModel.provider.${id}`);
}

const readinessStatusKeys = {
  ready: "planningModel.readiness.status.ready",
  demo: "planningModel.readiness.status.demo",
  missing_model: "planningModel.readiness.status.missingModel",
  missing_key: "planningModel.readiness.status.missingKey",
  local_unavailable: "planningModel.readiness.status.localUnavailable",
  local_model_not_selected: "planningModel.readiness.status.localModelNotSelected",
  local_model_missing: "planningModel.readiness.status.localModelMissing",
  local_selected_not_vision: "planningModel.readiness.status.localSelectedNotVision",
  local_no_vision_model: "planningModel.readiness.status.localNoVisionModel",
  chatgpt_check_required: "planningModel.readiness.status.chatgptCheckRequired",
  chatgpt_cli_missing: "planningModel.readiness.status.chatgptCliMissing",
  chatgpt_signed_out: "planningModel.readiness.status.chatgptSignedOut",
  chatgpt_supported: "planningModel.readiness.status.chatgptSupported",
  unsupported_provider: "planningModel.readiness.status.unsupportedProvider",
};

const readinessActionKeys = {
  enter_model: "planningModel.readiness.action.enterModel",
  configure_key: "planningModel.readiness.action.configureKey",
  start_ollama: "planningModel.readiness.action.startOllama",
  select_vision_model: "planningModel.readiness.action.selectVisionModel",
  pull_vision_model: "planningModel.readiness.action.pullVisionModel",
  check_chatgpt_cli: "planningModel.readiness.action.checkChatgptCli",
  sign_in_chatgpt: "planningModel.readiness.action.signInChatgpt",
  choose_supported_provider: "planningModel.readiness.action.chooseSupportedProvider",
};

function currentPlanningReadinessKey() {
  return `${planningDraft.provider}\u0000${planningDraft.model.trim()}`;
}

function normalizeModelAvailability(report) {
  const readiness = report?.readiness;
  if (
    !readiness ||
    typeof readiness !== "object" ||
    typeof readiness.status !== "string" ||
    !Object.hasOwn(readinessStatusKeys, readiness.status) ||
    typeof readiness.action !== "string" ||
    typeof readiness.ready !== "boolean" ||
    typeof readiness.realWork !== "boolean" ||
    typeof readiness.requiresDryRun !== "boolean"
  ) {
    return null;
  }
  const recommended =
    typeof readiness.recommendedLocalModel === "string" &&
    readiness.recommendedLocalModel.length <= 256
      ? readiness.recommendedLocalModel
      : null;
  const ollama = report.ollama;
  const normalizedOllama =
    ollama &&
    typeof ollama.available === "boolean" &&
    Array.isArray(ollama.models) &&
    Array.isArray(ollama.visionModels)
      ? {
          available: ollama.available,
          models: ollama.models
            .filter((model) => typeof model === "string" && model.length <= 256)
            .slice(0, 500),
          visionModels: ollama.visionModels
            .filter((model) => typeof model === "string" && model.length <= 256)
            .slice(0, 500),
        }
      : null;
  return {
    readiness: {
      status: readiness.status,
      ready: readiness.ready,
      realWork: readiness.realWork,
      requiresDryRun: readiness.requiresDryRun,
      action: readiness.action,
      recommendedLocalModel: recommended,
    },
    ollama: normalizedOllama,
  };
}

function renderPlanningReadiness(report) {
  const panel = byId("planning-readiness");
  const detail = byId("planning-readiness-detail");
  const ollama = byId("planning-ollama-models");
  const action = buttons.planningReadinessAction;
  const requestKey = currentPlanningReadinessKey();
  const current = planningReadinessFor === requestKey ? report : null;
  const checking = planningReadinessLoadState === "checking";
  const failed = planningReadinessLoadState === "failed";

  panel.hidden = !current && !failed;
  detail.textContent = "";
  ollama.hidden = true;
  ollama.textContent = "";
  action.hidden = true;
  action.textContent = "";
  action.disabled = busy || checking;
  buttons.planningReadinessCheck.disabled = busy || checking;
  buttons.planningReadinessCheck.textContent = i18n.t(
    checking ? "planningModel.readiness.checking" : "planningModel.readiness.check",
  );
  const modelList = byId("planning-ollama-model-list");
  if (planningDraft.provider !== "local" || failed) modelList.replaceChildren();

  if (failed) {
    detail.textContent = i18n.t("planningModel.readiness.failed");
    return;
  }
  if (!current) return;

  const { readiness, ollama: discovery } = current;
  detail.textContent = i18n.t(readinessStatusKeys[readiness.status], {
    provider: planningProviderLabel(planningDraft.provider),
    model: readiness.recommendedLocalModel ?? planningDraft.model.trim(),
    recommended: readiness.recommendedLocalModel ?? "",
  });

  if (discovery?.available) {
    const summary = i18n.t("planningModel.readiness.ollamaFound", {
      count: discovery.models.length,
      vision: discovery.visionModels.length,
    });
    const recommendation = readiness.recommendedLocalModel
      ? ` ${i18n.t("planningModel.readiness.recommended", {
          model: readiness.recommendedLocalModel,
        })}`
      : "";
    ollama.textContent = `${summary}${recommendation}`;
    ollama.hidden = false;
    modelList.replaceChildren(...discovery.models.map((model) => new Option(model, model)));
  } else {
    modelList.replaceChildren();
  }

  const actionKey = readinessActionKeys[readiness.action];
  if (actionKey) {
    action.hidden = false;
    action.textContent = i18n.t(actionKey);
  }
}

function renderPlanningModel(syncDraft = false) {
  if (syncDraft && planningModelStatus) {
    planningDraft = {
      provider: planningModelStatus.provider,
      model: planningModelStatus.model,
    };
  }
  buttons.planningProviderSelect.value = planningDraft.provider;
  if (document.activeElement !== buttons.planningModelName) {
    buttons.planningModelName.value = planningDraft.model;
  }
  const current = planningModelStatus;
  const state = byId("planning-model-state");
  const readiness =
    planningReadinessFor === currentPlanningReadinessKey() ? planningReadiness : null;
  if (planningReadinessLoadState === "checking") {
    state.className = "phase waiting";
    state.textContent = i18n.t("common.checking");
  } else if (readiness) {
    const ready = readiness.readiness.status === "ready";
    const demo = readiness.readiness.status === "demo";
    state.className = `phase ${ready ? "ready" : demo ? "waiting" : "bad"}`;
    state.textContent = i18n.t(
      ready
        ? "planningModel.readiness.stateReady"
        : demo
          ? "planningModel.readiness.stateDemo"
          : "planningModel.readiness.stateAttention",
    );
  } else {
    state.className = "phase";
    state.textContent =
      planningModelLoadState === "ready"
        ? i18n.t(`planningModel.provider.${planningDraft.provider}`)
        : i18n.t("common.checking");
  }
  byId("planning-model-current").textContent = current
    ? i18n.t(current.configured ? "planningModel.current" : "planningModel.default", {
        provider: planningProviderLabel(current.provider),
        model: current.model,
      })
    : "";
  buttons.planningModelSave.disabled =
    busy ||
    planningModelLoadState !== "ready" ||
    !planningDraft.model.trim() ||
    planningDraft.provider === "magpie";
  buttons.planningModelName.readOnly = planningDraft.provider === "magpie";

  for (const [id, view] of Object.entries(planningKeyViews)) {
    const provider = planningProvider(id);
    const configured = Boolean(provider?.configuredKey);
    view.state.textContent = i18n.t(
      configured ? "planningModel.configured" : "planningModel.notConfigured",
    );
    view.save.disabled = busy || !provider?.requiresKey;
    view.clear.disabled = busy || !configured;
  }

  const result = byId("planning-model-result");
  result.className = "result";
  renderOllamaLifecycle();
  renderChatGptPlan();
  result.hidden = !planningModelNotice;
  if (planningModelNotice) {
    result.textContent = i18n.t(planningModelNotice.key, planningModelNotice.values);
    result.classList.add(planningModelNotice.kind === "error" ? "bad" : "ok");
  }
  renderPlanningReadiness(readiness);
}

async function refreshPlanningModelSettings(syncDraft = false) {
  try {
    const next = await invoke("model_settings_get");
    if (!next || !Array.isArray(next.providers)) throw new Error("invalid model settings");
    planningModelStatus = next;
    planningModelLoadState = "ready";
    if (syncDraft || !planningDraft.model) {
      planningDraft = { provider: next.provider, model: next.model };
    }
  } catch {
    planningModelLoadState = "unavailable";
  }
  renderPlanningModel();
}

async function refreshPlanningReadiness() {
  const provider = planningDraft.provider;
  const model = planningDraft.model.trim();
  const requestKey = currentPlanningReadinessKey();
  const request = ++planningReadinessRequest;
  planningReadinessFor = requestKey;
  planningReadiness = null;
  planningReadinessLoadState = "checking";
  renderPlanningModel();
  try {
    const response = await invoke("model_readiness_check", { provider, model });
    if (request !== planningReadinessRequest) return;
    const normalized = normalizeModelAvailability(response);
    if (!normalized) throw new Error("invalid model availability");
    planningReadiness = normalized;
    planningReadinessLoadState = "ready";
  } catch {
    if (request !== planningReadinessRequest) return;
    planningReadiness = null;
    planningReadinessLoadState = "failed";
  }
  if (request === planningReadinessRequest) renderPlanningModel();
}

async function runPlanningReadinessAction() {
  const report =
    planningReadinessFor === currentPlanningReadinessKey() ? planningReadiness : null;
  if (!report) return;
  const { action, recommendedLocalModel } = report.readiness;
  if (action === "enter_model") {
    buttons.planningModelName.focus();
    return;
  }
  if (action === "configure_key") {
    planningKeyViews[planningDraft.provider]?.input.focus();
    return;
  }
  if (action === "choose_supported_provider") {
    buttons.planningProviderSelect.focus();
    return;
  }
  if (action === "select_vision_model" && recommendedLocalModel) {
    planningDraft.model = recommendedLocalModel;
    buttons.planningModelName.value = recommendedLocalModel;
    await savePlanningModel();
    return;
  }
  await refreshPlanningReadiness();
}

async function savePlanningModel() {
  const provider = buttons.planningProviderSelect.value;
  const model = buttons.planningModelName.value.trim();
  busy = true;
  renderPlanningModel();
  try {
    planningModelStatus = await invoke("save_model_settings", { provider, model });
    planningDraft = { provider: planningModelStatus.provider, model: planningModelStatus.model };
    planningModelNotice = {
      kind: "ok",
      key: "planningModel.saved",
      values: {
        provider: planningProviderLabel(planningModelStatus.provider),
        model: planningModelStatus.model,
      },
    };
  } catch (error) {
    planningModelNotice = {
      kind: "error",
      key: "planningModel.failed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderPlanningModel();
  }
  await refreshPlanningReadiness();
}

async function savePlanningModelKey(provider) {
  const view = planningKeyViews[provider];
  const apiKey = view.input.value;
  busy = true;
  renderPlanningModel();
  try {
    const verdict = await invoke("verify_model_key", { provider, apiKey });
    if (verdict === "refused") {
      planningModelNotice = {
        kind: "error",
        key: "planningModel.key.refused",
        values: { provider: planningProviderLabel(provider) },
      };
      return;
    }
    planningModelStatus = await invoke("save_model_key", { provider, apiKey });
    view.input.value = "";
    planningModelNotice = {
      kind: verdict === "valid" ? "ok" : "warn",
      key:
        verdict === "valid"
          ? "planningModel.key.validated"
          : verdict === "limited"
            ? "planningModel.key.limited"
            : "planningModel.key.unverified",
      values: { provider: planningProviderLabel(provider) },
    };
  } catch (error) {
    const invalid = /format is invalid|cannot be empty/i.test(String(error));
    planningModelNotice = invalid
      ? { kind: "error", key: "planningModel.key.invalid" }
      : {
          kind: "error",
          key: "planningModel.failed",
          values: { error: String(error) },
        };
  } finally {
    busy = false;
    render(snapshot);
    renderPlanningModel();
  }
  await refreshPlanningReadiness();
}

async function clearPlanningModelKey(provider) {
  busy = true;
  renderPlanningModel();
  try {
    planningModelStatus = await invoke("clear_model_key", { provider });
    planningModelNotice = {
      kind: "ok",
      key: "planningModel.key.cleared",
      values: { provider: planningProviderLabel(provider) },
    };
  } catch (error) {
    planningModelNotice = {
      kind: "error",
      key: "planningModel.failed",
      values: { error: String(error) },
    };
  } finally {
    busy = false;
    render(snapshot);
    renderPlanningModel();
  }
  await refreshPlanningReadiness();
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

function renderShortcutSettings(settings) {
  buttons.shortcutTalk.value = settings?.talk ?? "";
  buttons.shortcutStop.value = settings?.stop ?? "";
  buttons.shortcutOpen.value = settings?.open ?? "";
}

function renderShortcutResult(tone, message) {
  const result = byId("shortcut-result");
  result.hidden = !message;
  result.className = `result${tone ? ` ${tone}` : ""}`;
  result.textContent = message ?? "";
}

function brainRuntimeStatusIsValid(status) {
  const states = new Set(["managed", "reused", "starting", "stopped", "conflict", "external"]);
  return Boolean(
    status &&
      states.has(status.state) &&
      (status.running === true || status.running === false || status.running === null) &&
      typeof status.canRestart === "boolean",
  );
}

function renderBrainRuntime() {
  const state = brainRuntimeLoaded
    ? brainRuntimeStatus.state
    : brainRuntimeError
      ? "unavailable"
      : "checking";
  const panel = byId("brain-runtime-panel");
  panel.dataset.state = state;
  byId("brain-runtime-state").textContent = i18n.t(`brainRestart.state.${state}`);
  const detailKey = `brainRestart.detail.${state}`;
  byId("brain-runtime-detail").textContent =
    state === "unavailable"
      ? i18n.t(detailKey, { error: brainRuntimeError ?? "" })
      : i18n.t(detailKey);
  byId("brain-runtime-note").textContent = i18n.t(
    brainAutoStart ? "brainRestart.note" : "brainRestart.autoStartOff",
  );
  buttons.brainRestart.disabled =
    busy ||
    brainRestartBusy ||
    !brainRuntimeLoaded ||
    !brainRuntimeStatus.canRestart ||
    !brainAutoStart;
  buttons.brainRestart.textContent = i18n.t(
    brainRestartBusy ? "brainRestart.restarting" : "brainRestart.action",
  );
}

function renderBrainSettings() {
  buttons.brainAutoStart.checked = brainAutoStart;
  buttons.brainAutoStart.disabled = busy || !brainSettingsLoaded;
  renderBrainRuntime();
  const result = byId("brain-auto-result");
  result.className = "result";
  const notice = brainRuntimeNotice ?? brainAutoNotice;
  result.hidden = !notice;
  result.textContent = notice
    ? i18n.t(notice.key, notice.values ?? {})
    : "";
  if (notice) result.classList.add(notice.tone);
}

async function refreshBrainSettings() {
  try {
    const settings = await invoke("brain_settings_get");
    if (!settings || typeof settings.autoStart !== "boolean") {
      throw new Error("invalid brain settings");
    }
    brainAutoStart = settings.autoStart;
    brainSettingsLoaded = true;
    brainAutoNotice = null;
  } catch (error) {
    brainSettingsLoaded = false;
    brainAutoNotice = {
      tone: "bad",
      key: "brainAuto.unavailable",
      values: { error: String(error) },
    };
  }
  renderBrainSettings();
}

function scheduleBrainRuntimeRefresh() {
  clearTimeout(brainRuntimeRefreshTimer);
  brainRuntimeRefreshTimer = null;
  if (
    brainRuntimeLoaded &&
    brainRuntimeStatus.state === "starting" &&
    document.body.dataset.pane === "system" &&
    !busy
  ) {
    brainRuntimeRefreshTimer = setTimeout(() => {
      if (document.body.dataset.pane === "system" && !busy) {
        void refreshBrainRuntimeStatus();
      }
    }, 1000);
  }
}

async function refreshBrainRuntimeStatus() {
  const request = ++brainRuntimeRequest;
  try {
    const status = await invoke("brain_runtime_status_get");
    if (!brainRuntimeStatusIsValid(status)) throw new Error("invalid brain runtime status");
    if (request !== brainRuntimeRequest) return;
    brainRuntimeStatus = status;
    brainRuntimeLoaded = true;
    brainRuntimeError = null;
  } catch (error) {
    if (request !== brainRuntimeRequest) return;
    brainRuntimeStatus = { state: "checking", running: null, canRestart: false };
    brainRuntimeLoaded = false;
    brainRuntimeError = String(error);
  }
  renderBrainSettings();
  scheduleBrainRuntimeRefresh();
}

async function restartLocalBrain() {
  if (brainRestartBusy) return;
  const request = ++brainRuntimeRequest;
  busy = true;
  brainRestartBusy = true;
  brainRuntimeNotice = null;
  render(snapshot);
  try {
    const result = await invoke("restart_local_brain");
    if (
      !result ||
      typeof result.restarted !== "boolean" ||
      !brainRuntimeStatusIsValid(result.status)
    ) {
      throw new Error("invalid brain restart result");
    }
    if (request !== brainRuntimeRequest) return;
    brainRuntimeStatus = result.status;
    brainRuntimeLoaded = true;
    brainRuntimeError = null;
    brainRuntimeNotice = result.restarted
      ? { tone: "ok", key: "brainRestart.restarted" }
      : { tone: "bad", key: "brainRestart.notManaged" };
    brainAutoNotice = null;
  } catch (error) {
    if (request !== brainRuntimeRequest) return;
    brainRuntimeNotice = {
      tone: "bad",
      key: "brainRestart.failed",
      values: { error: String(error) },
    };
  } finally {
    brainRestartBusy = false;
    finishBusy();
    scheduleBrainRuntimeRefresh();
  }
}

async function saveBrainAutoStart() {
  busy = true;
  brainAutoNotice = null;
  brainRuntimeNotice = null;
  render(snapshot);
  try {
    const saved = await invoke("save_brain_settings", {
      settings: { autoStart: buttons.brainAutoStart.checked },
    });
    if (!saved || typeof saved.autoStart !== "boolean") {
      throw new Error("invalid brain settings");
    }
    brainAutoStart = saved.autoStart;
    brainSettingsLoaded = true;
    brainAutoNotice = { tone: "ok", key: "brainAuto.saved" };
  } catch (error) {
    brainAutoNotice = {
      tone: "bad",
      key: "brainAuto.saveFailed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderBrainSettings();
  }
}

function renderStartupRegistration() {
  buttons.startupRegistrationEnabled.checked =
    startupRegistrationLoaded && startupRegistration.enabled;
  buttons.startupRegistrationEnabled.disabled =
    busy || !startupRegistrationLoaded;
  renderContentNotice(byId("startup-registration-result"), startupRegistrationNotice);
}

function startupRegistrationIsValid(value) {
  return Boolean(
    value &&
      typeof value.enabled === "boolean" &&
      typeof value.registered === "boolean" &&
      typeof value.needsRepair === "boolean" &&
      (!value.needsRepair || (value.registered && !value.enabled)),
  );
}

async function refreshStartupRegistration() {
  try {
    const status = await invoke("startup_registration_get");
    if (!startupRegistrationIsValid(status)) throw new Error("invalid startup registration");
    startupRegistration = status;
    startupRegistrationLoaded = true;
    startupRegistrationNotice = null;
  } catch (error) {
    startupRegistrationLoaded = false;
    startupRegistrationNotice = {
      tone: "bad",
      key: "startupRegistration.unavailable",
      values: { error: String(error) },
    };
  }
  renderStartupRegistration();
}

async function saveStartupRegistration() {
  if (!startupRegistrationLoaded || busy) return;
  const enabled = buttons.startupRegistrationEnabled.checked;
  busy = true;
  startupRegistrationNotice = null;
  render(snapshot);
  try {
    const status = await invoke("set_startup_registration", { enabled });
    if (!startupRegistrationIsValid(status) || status.enabled !== enabled) {
      throw new Error("invalid saved startup registration");
    }
    startupRegistration = status;
    startupRegistrationLoaded = true;
    startupRegistrationNotice = {
      tone: "ok",
      key: enabled
        ? "startupRegistration.enabledSaved"
        : "startupRegistration.disabledSaved",
    };
  } catch (error) {
    startupRegistrationNotice = {
      tone: "bad",
      key: "startupRegistration.saveFailed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderStartupRegistration();
  }
}

function renderAbout() {
  byId("about-version").textContent = aboutVersion
    ? `v${aboutVersion}`
    : i18n.t("about.versionUnavailable");
  buttons.diagnosticCopy.disabled =
    diagnosticBusy || !aboutVersionLoaded || !snapshot;
  renderContentNotice(byId("diagnostic-result"), diagnosticNotice);
}

async function refreshAppVersion() {
  try {
    const version = await invoke("app_version");
    if (
      typeof version !== "string" ||
      version.length > 48 ||
      !/^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$/.test(version)
    ) {
      throw new Error("invalid app version");
    }
    aboutVersion = version;
    aboutVersionLoaded = true;
  } catch {
    aboutVersion = "";
    aboutVersionLoaded = false;
  }
  renderAbout();
}

async function copyDiagnosticReport() {
  if (diagnosticBusy || !aboutVersionLoaded || !snapshot) return;
  diagnosticBusy = true;
  diagnosticNotice = null;
  renderAbout();
  try {
    const copiedBytes = await invoke("diagnostic_report_copy");
    if (!Number.isInteger(copiedBytes) || copiedBytes <= 0 || copiedBytes > 1024 * 1024) {
      throw new Error("invalid diagnostic report result");
    }
    diagnosticNotice = { tone: "ok", key: "about.copied" };
  } catch {
    diagnosticNotice = { tone: "bad", key: "about.copyFailed" };
  } finally {
    diagnosticBusy = false;
    renderAbout();
  }
}

function privacyPolicyIsValid(policy) {
  return Boolean(
    policy &&
      typeof policy.connected === "boolean" &&
      typeof policy.captureActive === "boolean" &&
      typeof policy.mode === "string" &&
      policy.mode.length <= 64 &&
      ["idle", "whole_desktop", "single_app"].includes(policy.captureScope) &&
      (policy.targetApp === null ||
        (typeof policy.targetApp === "string" && policy.targetApp.length <= 512)) &&
      typeof policy.annotationsInCapture === "boolean" &&
      typeof policy.overlayExcluded === "boolean" &&
      policy.passwordManagerProtection === true,
  );
}

function renderPrivacyPolicy() {
  const state = byId("privacy-state");
  const result = byId("privacy-result");
  const targetRow = byId("privacy-target-row");
  if (!privacyPolicyLoaded || !privacyPolicy) {
    state.textContent = i18n.t(privacyPolicyFailed ? "privacy.unavailable" : "privacy.loading");
    for (const id of [
      "privacy-mode",
      "privacy-scope",
      "privacy-target",
      "privacy-annotations",
      "privacy-overlay",
      "privacy-passwords",
    ]) {
      byId(id).textContent = "—";
    }
    targetRow.hidden = true;
    result.hidden = !privacyPolicyFailed;
    result.className = "result bad";
    result.textContent = privacyPolicyFailed ? i18n.t("privacy.unavailable") : "";
    return;
  }
  const policy = privacyPolicy;
  const modeKeys = {
    "dry-run": "mode.dryRun",
    guide: "mode.guide",
    drive: "mode.drive",
    background: "mode.background",
    idle: "privacy.state.idle",
  };
  state.textContent = i18n.t(
    policy.captureActive
      ? "privacy.state.capturing"
      : policy.connected
        ? "privacy.state.waiting"
        : "privacy.state.idle",
  );
  byId("privacy-mode").textContent = modeKeys[policy.mode]
    ? i18n.t(modeKeys[policy.mode])
    : policy.mode;
  byId("privacy-scope").textContent = i18n.t(
    policy.captureScope === "single_app"
      ? "privacy.scope.single"
      : policy.captureScope === "whole_desktop"
        ? "privacy.scope.whole"
        : "privacy.scope.idle",
  );
  targetRow.hidden = !policy.targetApp;
  byId("privacy-target").textContent = policy.targetApp ?? "";
  byId("privacy-annotations").textContent = i18n.t(
    policy.annotationsInCapture
      ? "privacy.annotations.included"
      : "privacy.annotations.excluded",
  );
  byId("privacy-overlay").textContent = i18n.t(
    policy.overlayExcluded ? "privacy.overlay.excluded" : "privacy.overlay.included",
  );
  byId("privacy-passwords").textContent = i18n.t("privacy.passwords.enforced");
  result.hidden = true;
  result.textContent = "";
}

async function refreshPrivacyPolicy() {
  try {
    const policy = await invoke("privacy_capture_policy");
    if (!privacyPolicyIsValid(policy)) throw new Error("invalid privacy policy");
    privacyPolicy = policy;
    privacyPolicyLoaded = true;
    privacyPolicyFailed = false;
  } catch {
    privacyPolicy = null;
    privacyPolicyLoaded = false;
    privacyPolicyFailed = true;
  }
  renderPrivacyPolicy();
}

const capabilityIds = ["capture", "microphone", "speaker", "input", "passwordMask"];
const capabilityStates = new Set(["ready", "needsAttention", "unavailable"]);

function normalizeCapabilityReadiness(value) {
  if (!value || !Array.isArray(value.checks) || value.checks.length !== capabilityIds.length) {
    throw new Error("invalid capability readiness");
  }
  const seen = new Set();
  const checks = value.checks.map((check) => {
    if (
      !check ||
      !capabilityIds.includes(check.id) ||
      seen.has(check.id) ||
      !capabilityStates.has(check.state) ||
      typeof check.reason !== "string" ||
      !/^[A-Za-z]{1,48}$/.test(check.reason) ||
      !(
        check.count === null ||
        (check.count === undefined) ||
        (Number.isInteger(check.count) && check.count >= 0 && check.count <= 1024)
      )
    ) {
      throw new Error("invalid capability check");
    }
    seen.add(check.id);
    return {
      id: check.id,
      state: check.state,
      reason: check.reason,
      count: Number.isInteger(check.count) ? check.count : null,
    };
  });
  if (!capabilityIds.every((id) => seen.has(id))) {
    throw new Error("incomplete capability readiness");
  }
  return { checks };
}

function capabilityRow(check, allowActions = true) {
  const article = node("article", "capability-check");
  const copy = node("div");
  copy.append(
    node("strong", "", i18n.t(`capabilities.item.${check.id}`)),
    node(
      "p",
      "copy",
      i18n.t(`capabilities.reason.${check.id}.${check.reason}`, {
        count: check.count ?? 0,
      }),
    ),
  );
  const actions = node("div", "capability-check-actions");
  const stateClass =
    check.state === "ready" ? "ready" : check.state === "needsAttention" ? "waiting" : "bad";
  actions.append(node("span", `phase ${stateClass}`, i18n.t(`capabilities.state.${check.state}`)));
  if (allowActions && check.state !== "ready") {
    const action =
      check.id === "microphone" ? "voice" : check.id === "speaker" ? "sound" : "recheck";
    const button = node("button", "ghost", i18n.t(`capabilities.action.${action}`));
    button.type = "button";
    button.disabled = capabilityBusy;
    button.addEventListener("click", () => {
      void runCapabilityAction(action);
    });
    actions.append(button);
  }
  article.append(copy, actions);
  return article;
}

function renderCapabilityList(checks, allowActions = true) {
  const list = byId("capability-list");
  list.replaceChildren(...checks.map((check) => capabilityRow(check, allowActions)));
  const onboardingList = byId("onboarding-capability-list");
  if (onboardingList) {
    onboardingList.replaceChildren(
      ...checks.map((check) => capabilityRow(check, false)),
    );
  }
}

function renderCapabilityReadiness() {
  const summary = byId("capability-summary");
  const result = byId("capability-result");
  buttons.capabilityRecheck.disabled = capabilityBusy;

  if (!capabilityReadiness) {
    summary.textContent = i18n.t(capabilityBusy ? "common.checking" : "common.starting");
    summary.className = "phase waiting";
    renderCapabilityList([]);
  } else {
    const unavailable = capabilityReadiness.checks.filter(
      (check) => check.state === "unavailable",
    ).length;
    const attention = capabilityReadiness.checks.filter(
      (check) => check.state === "needsAttention",
    ).length;
    if (unavailable > 0) {
      summary.textContent = i18n.t("capabilities.summary.unavailable", { count: unavailable });
      summary.className = "phase bad";
    } else if (attention > 0) {
      summary.textContent = i18n.t("capabilities.summary.attention", { count: attention });
      summary.className = "phase waiting";
    } else {
      summary.textContent = i18n.t("capabilities.summary.ready");
      summary.className = "phase ready";
    }
    renderCapabilityList(capabilityReadiness.checks);
  }

  result.hidden = !capabilityNotice;
  result.className = `result ${capabilityNotice?.tone ?? ""}`.trim();
  result.textContent = capabilityNotice
    ? i18n.t(capabilityNotice.key, capabilityNotice.values ?? {})
    : "";
}

async function refreshCapabilityReadiness(announce = false) {
  if (capabilityBusy) return;
  capabilityBusy = true;
  if (announce) capabilityNotice = null;
  renderCapabilityReadiness();
  try {
    capabilityReadiness = normalizeCapabilityReadiness(await invoke("capability_readiness_get"));
    if (announce) capabilityNotice = { tone: "ok", key: "capabilities.rechecked" };
  } catch (error) {
    capabilityNotice = {
      tone: "bad",
      key: "capabilities.checkFailed",
      values: { error: String(error) },
    };
  } finally {
    capabilityBusy = false;
    renderCapabilityReadiness();
  }
}

async function runCapabilityAction(action) {
  if (action === "voice") {
    activatePane("voice");
    capabilityNotice = { tone: "ok", key: "capabilities.voiceOpened" };
    renderCapabilityReadiness();
    requestAnimationFrame(() => {
      byId("microphone-card").scrollIntoView({ block: "nearest" });
      buttons.microphoneSelect.focus();
    });
    return;
  }
  if (action === "sound") {
    try {
      await invoke("open_sound_settings");
      capabilityNotice = { tone: "ok", key: "capabilities.soundOpened" };
    } catch (error) {
      capabilityNotice = {
        tone: "bad",
        key: "capabilities.openSoundFailed",
        values: { error: String(error) },
      };
    }
    renderCapabilityReadiness();
    return;
  }
  await refreshCapabilityReadiness(true);
}

function renderSafetySettings() {
  buttons.safetyConfirmRisky.checked = safetyDraft.confirmRisky;
  buttons.safetyConfirmRisky.disabled = busy || !safetySettingsLoaded;
  buttons.safetyCountdown.value = String(safetyDraft.countdownS);
  buttons.safetyCountdown.disabled = busy || !safetySettingsLoaded;
  if (buttons.safetyPointerTolerance) {
    buttons.safetyPointerTolerance.value = pointerTolerance;
    buttons.safetyPointerTolerance.disabled = busy || !pointerToleranceLoaded;
  }
  buttons.safetySave.disabled = busy || !safetySettingsLoaded;
  renderContentNotice(byId("safety-result"), safetyNotice);
}

async function refreshPointerTolerance() {
  try {
    const value = await invoke("pointer_tolerance_get");
    if (!["sensitive", "standard", "assistive"].includes(value)) {
      throw new Error("invalid pointer tolerance");
    }
    pointerTolerance = value;
    pointerToleranceLoaded = true;
  } catch {
    pointerToleranceLoaded = false;
  }
  renderSafetySettings();
}

async function savePointerTolerance() {
  const value = buttons.safetyPointerTolerance?.value ?? "standard";
  busy = true;
  render(snapshot);
  try {
    const saved = await invoke("pointer_tolerance_set", { value });
    if (!["sensitive", "standard", "assistive"].includes(saved)) {
      throw new Error("invalid saved pointer tolerance");
    }
    pointerTolerance = saved;
    pointerToleranceLoaded = true;
    safetyNotice = { tone: "ok", key: "safety.pointerTolerance.saved" };
  } catch (error) {
    safetyNotice = {
      tone: "bad",
      key: "safety.pointerTolerance.failed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderSafetySettings();
  }
}

function renderOllamaLifecycle() {
  const select = buttons.ollamaLifecycle;
  if (!select) return;
  const running = Boolean(ollamaStatus?.running);
  select.value = running ? "running" : "stopped";
  select.disabled = busy;
  if (buttons.ollamaVisionModel && !buttons.ollamaVisionModel.value) {
    const recommended =
      planningReadiness?.recommendedLocalModel ??
      ollamaStatus?.discovery?.visionModels?.[0] ??
      "";
    buttons.ollamaVisionModel.value = recommended;
  }
  buttons.ollamaStart.disabled = busy || running;
  buttons.ollamaPull.disabled = busy || !buttons.ollamaVisionModel.value.trim();
  buttons.ollamaCancel.disabled = busy;
  renderContentNotice(byId("planning-ollama-result"), ollamaNotice);
}

async function refreshOllamaStatus() {
  try {
    ollamaStatus = await invoke("ollama_status");
  } catch (error) {
    ollamaStatus = null;
    ollamaNotice = {
      tone: "bad",
      key: "planningModel.ollama.unavailable",
      values: { error: String(error) },
    };
  }
  renderOllamaLifecycle();
}

async function startOllama() {
  busy = true;
  ollamaNotice = null;
  renderOllamaLifecycle();
  try {
    ollamaStatus = await invoke("ollama_start");
    ollamaNotice = { tone: "ok", key: "planningModel.ollama.started" };
  } catch (error) {
    ollamaNotice = {
      tone: "bad",
      key: "planningModel.ollama.failed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderOllamaLifecycle();
    await refreshPlanningReadiness();
  }
}

async function pullOllamaVisionModel() {
  const model = buttons.ollamaVisionModel?.value.trim();
  if (!model) return;
  busy = true;
  ollamaNotice = null;
  renderOllamaLifecycle();
  try {
    ollamaStatus = await invoke("ollama_pull", { model });
    ollamaNotice = { tone: "ok", key: "planningModel.ollama.pulled", values: { model } };
  } catch (error) {
    ollamaNotice = {
      tone: "bad",
      key: "planningModel.ollama.failed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderOllamaLifecycle();
  }
}

async function cancelOllamaPull() {
  busy = true;
  renderOllamaLifecycle();
  try {
    ollamaStatus = await invoke("ollama_cancel");
    ollamaNotice = { tone: "ok", key: "planningModel.ollama.cancelled" };
  } catch (error) {
    ollamaNotice = {
      tone: "bad",
      key: "planningModel.ollama.failed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderOllamaLifecycle();
  }
}

function renderChatGptPlan() {
  const row = buttons.chatGptRow;
  if (!row) return;
  row.hidden = planningDraft.provider !== "chatgpt";
  if (row.hidden) return;
  const status = chatGptStatus;
  const label = buttons.chatGptState;
  if (!status) {
    label.textContent = i18n.t("common.checking");
  } else if (status.usable) {
    label.textContent = i18n.t("planningModel.chatgpt.signedIn");
  } else if (status.signIn === "missing") {
    label.textContent = i18n.t("planningModel.chatgpt.cliMissing");
  } else if (status.signIn === "signed_out") {
    label.textContent = i18n.t("planningModel.chatgpt.signedOut");
  } else {
    label.textContent = i18n.t("planningModel.chatgpt.unknown");
  }
  buttons.chatGptCheck.disabled = busy;
  buttons.chatGptLogin.disabled = busy || !status || status.usable;
  buttons.chatGptCancel.disabled = busy || !status || status.progress !== "waiting";
  renderContentNotice(byId("planning-chatgpt-result"), chatGptNotice);
}

async function refreshChatGptStatus() {
  if (planningDraft.provider !== "chatgpt") {
    renderChatGptPlan();
    return;
  }
  try {
    chatGptStatus = await invoke("chatgpt_status");
  } catch (error) {
    chatGptStatus = null;
    chatGptNotice = {
      tone: "bad",
      key: "planningModel.chatgpt.failed",
      values: { error: String(error) },
    };
  }
  renderChatGptPlan();
}

async function startChatGptSignIn() {
  busy = true;
  chatGptNotice = null;
  renderChatGptPlan();
  try {
    chatGptStatus = await invoke("chatgpt_login");
    chatGptNotice = { tone: "ok", key: "planningModel.chatgpt.loginStarted" };
  } catch (error) {
    chatGptNotice = {
      tone: "bad",
      key: "planningModel.chatgpt.failed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderChatGptPlan();
  }
}

async function cancelChatGptSignIn() {
  try {
    await invoke("chatgpt_cancel");
  } catch {
    /* The sign-in may already be gone; nothing to undo. */
  }
  await refreshChatGptStatus();
}

function renderUpdateManager() {
  const state = updateState;
  const line = byId("update-state");
  if (!line) return;
  if (!state) {
    line.textContent = "";
  } else if (state.phase === "available" && state.offer) {
    line.textContent = i18n.t("update.available", { version: state.offer.version });
  } else if (state.phase === "ready") {
    line.textContent = i18n.t("update.ready", { version: state.offer?.version ?? "" });
  } else {
    line.textContent = i18n.t("update.current", { version: state.currentVersion ?? "" });
  }
  buttons.updateDailyCheck.checked = Boolean(state?.dailyOptIn);
  buttons.updateDailyCheck.disabled = busy;
  buttons.updateCheck.disabled = busy;
  buttons.updateDownload.disabled = busy || state?.phase !== "available";
  buttons.updateInstall.disabled = busy || state?.phase !== "ready";
  buttons.updateRollback.disabled = busy || !state?.rollbackVersion;
  renderContentNotice(byId("update-result"), updateNotice);
}

async function refreshUpdateState() {
  try {
    updateState = await invoke("update_status");
  } catch (error) {
    updateState = null;
    updateNotice = {
      tone: "bad",
      key: "update.failed",
      values: { error: String(error) },
    };
  }
  renderUpdateManager();
}

async function runUpdateAction(action) {
  busy = true;
  updateNotice = null;
  renderUpdateManager();
  try {
    updateState = await invoke(action);
    updateNotice = { tone: "ok", key: `update.${action}` };
  } catch (error) {
    updateNotice = {
      tone: "bad",
      key: "update.failed",
      values: { error: String(error) },
    };
    await refreshUpdateState();
  } finally {
    finishBusy();
    renderUpdateManager();
  }
}

async function saveUpdateDailyCheck() {
  busy = true;
  renderUpdateManager();
  try {
    updateState = await invoke("update_daily", { enabled: buttons.updateDailyCheck.checked });
  } catch (error) {
    updateNotice = {
      tone: "bad",
      key: "update.failed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderUpdateManager();
  }
}

async function runDemoFirstTask() {
  busy = true;
  demoNotice = null;
  render(snapshot);
  try {
    await invoke("demo_first_task", { mode: "dry-run" });
    demoNotice = { tone: "ok", key: "onboarding.practice.demoStarted" };
  } catch (error) {
    demoNotice = {
      tone: "bad",
      key: "onboarding.practice.demoFailed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    render(snapshot);
    renderContentNotice(byId("onboarding-demo-result"), demoNotice);
  }
}

async function runInstantDemoTask() {
  busy = true;
  demoNotice = null;
  render(snapshot);
  try {
    await invoke("demo_first_task", { mode: "dry-run", instant: true });
    demoNotice = { tone: "ok", key: "onboarding.practice.instantDemoStarted" };
  } catch (error) {
    demoNotice = {
      tone: "bad",
      key: "onboarding.practice.demoFailed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    render(snapshot);
    renderContentNotice(byId("onboarding-demo-result"), demoNotice);
  }
}

async function refreshSafetySettings() {
  try {
    const settings = await invoke("safety_settings_get");
    if (
      !settings ||
      typeof settings.confirmRisky !== "boolean" ||
      !Number.isInteger(settings.countdownS) ||
      settings.countdownS < 1 ||
      settings.countdownS > 10
    ) {
      throw new Error("invalid safety settings");
    }
    safetyDraft = {
      confirmRisky: settings.confirmRisky,
      countdownS: settings.countdownS,
    };
    safetySettingsLoaded = true;
    safetyNotice = null;
  } catch (error) {
    safetySettingsLoaded = false;
    safetyNotice = {
      tone: "bad",
      key: "safety.unavailable",
      values: { error: String(error) },
    };
  }
  renderSafetySettings();
}

async function saveSafetySettings() {
  const countdown = Number(buttons.safetyCountdown.value);
  if (!Number.isInteger(countdown) || countdown < 1 || countdown > 10) {
    safetyNotice = { tone: "bad", key: "safety.invalidCountdown" };
    renderSafetySettings();
    return;
  }
  busy = true;
  safetyNotice = null;
  render(snapshot);
  try {
    const saved = await invoke("save_safety_settings", {
      settings: {
        confirmRisky: buttons.safetyConfirmRisky.checked,
        countdownS: countdown,
      },
    });
    if (
      !saved ||
      typeof saved.confirmRisky !== "boolean" ||
      !Number.isInteger(saved.countdownS) ||
      saved.countdownS < 1 ||
      saved.countdownS > 10
    ) {
      throw new Error("invalid saved safety settings");
    }
    safetyDraft = {
      confirmRisky: saved.confirmRisky,
      countdownS: saved.countdownS,
    };
    safetySettingsLoaded = true;
    safetyNotice = { tone: "ok", key: "safety.saved" };
  } catch (error) {
    safetyNotice = {
      tone: "bad",
      key: "safety.saveFailed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderSafetySettings();
  }
}

function renderContentNotice(element, notice) {
  element.hidden = !notice;
  element.className = "result";
  element.textContent = notice
    ? i18n.t(notice.key, notice.values ?? {})
    : "";
  if (notice) element.classList.add(notice.tone);
}

function memoryIsEmpty() {
  return (
    memoryState.contents.preferences.length === 0 &&
    memoryState.contents.tasks.length === 0
  );
}

function renderMemorySettings() {
  buttons.memoryEnabled.checked = contentSettings.memoryEnabled;
  buttons.memoryEnabled.disabled = busy || !contentSettingsLoaded;
  const warning = byId("memory-warning");
  warning.hidden = !memoryState.warning;
  warning.textContent = memoryState.warning ?? "";
  const list = byId("memory-list");
  const children = [];
  for (const [kind, entries] of [
    ["memory.kind.preference", memoryState.contents.preferences],
    ["memory.kind.task", memoryState.contents.tasks],
  ]) {
    for (const entry of entries) {
      const row = node("div", "content-entry");
      const body = node("div");
      body.append(node("strong", "", i18n.t(kind)), node("p", "", entry.text));
      row.append(body);
      children.push(row);
    }
  }
  if (!children.length) {
    children.push(node("p", "content-empty", i18n.t("memory.empty")));
  }
  list.replaceChildren(...children);
  buttons.memoryClear.disabled = busy || !contentSettingsLoaded || memoryIsEmpty();
  renderContentNotice(byId("memory-result"), memoryNotice);
}

function renderAppNotes() {
  buttons.appNotesEnabled.checked = contentSettings.appNotesEnabled;
  buttons.appNotesEnabled.disabled = busy || !contentSettingsLoaded;
  const apps = Object.entries(appNotesState.apps ?? {}).filter(
    ([app, lines]) =>
      typeof app === "string" &&
      Array.isArray(lines) &&
      lines.length > 0 &&
      lines.every((line) => typeof line === "string"),
  );
  const children = [];
  for (const [app, lines] of apps) {
    const row = node("div", "content-entry");
    const body = node("div");
    const list = node("ul");
    for (const line of lines) list.append(node("li", "", line));
    body.append(node("strong", "", app), list);
    const remove = node("button", "", i18n.t("appNotes.remove"));
    remove.type = "button";
    remove.disabled = busy || !contentSettingsLoaded;
    remove.addEventListener("click", () => removeAppNotes(app));
    row.append(body, remove);
    children.push(row);
  }
  if (!children.length) {
    children.push(node("p", "content-empty", i18n.t("appNotes.empty")));
  }
  byId("app-notes-list").replaceChildren(...children);
  buttons.appNoteAdd.disabled = busy || !contentSettingsLoaded;
  buttons.appNotesClear.disabled = busy || !contentSettingsLoaded || apps.length === 0;
  renderContentNotice(byId("app-notes-result"), appNotesNotice);
}

function normalizeMemoryState(value) {
  if (
    !value ||
    typeof value.enabled !== "boolean" ||
    !value.contents ||
    !Array.isArray(value.contents.preferences) ||
    !Array.isArray(value.contents.tasks) ||
    !value.contents.preferences.every((entry) => typeof entry?.text === "string") ||
    !value.contents.tasks.every((entry) => typeof entry?.text === "string")
  ) {
    throw new Error("invalid memory state");
  }
  return {
    enabled: value.enabled,
    contents: {
      preferences: value.contents.preferences,
      tasks: value.contents.tasks,
    },
    context: typeof value.context === "string" ? value.context : "",
    warning: typeof value.warning === "string" ? value.warning : null,
  };
}

function normalizeAppNotesState(value) {
  if (!value || typeof value.enabled !== "boolean" || !value.apps || typeof value.apps !== "object") {
    throw new Error("invalid per-app notes state");
  }
  return { enabled: value.enabled, apps: value.apps };
}

async function refreshContentSettings() {
  try {
    const [settings, memory, notes] = await Promise.all([
      invoke("content_settings_get"),
      invoke("memory_get"),
      invoke("app_notes_get"),
    ]);
    if (
      !settings ||
      typeof settings.memoryEnabled !== "boolean" ||
      typeof settings.appNotesEnabled !== "boolean"
    ) {
      throw new Error("invalid content settings");
    }
    contentSettings = {
      memoryEnabled: settings.memoryEnabled,
      appNotesEnabled: settings.appNotesEnabled,
    };
    memoryState = normalizeMemoryState(memory);
    appNotesState = normalizeAppNotesState(notes);
    contentSettingsLoaded = true;
    memoryNotice = null;
    appNotesNotice = null;
  } catch (error) {
    contentSettingsLoaded = false;
    const notice = {
      tone: "bad",
      key: "content.unavailable",
      values: { error: String(error) },
    };
    memoryNotice = notice;
    appNotesNotice = notice;
  }
  renderMemorySettings();
  renderAppNotes();
}

async function saveContentSettings() {
  busy = true;
  memoryNotice = null;
  appNotesNotice = null;
  render(snapshot);
  try {
    const saved = await invoke("save_content_settings", {
      settings: {
        memoryEnabled: buttons.memoryEnabled.checked,
        appNotesEnabled: buttons.appNotesEnabled.checked,
      },
    });
    if (
      !saved ||
      typeof saved.memoryEnabled !== "boolean" ||
      typeof saved.appNotesEnabled !== "boolean"
    ) {
      throw new Error("invalid saved content settings");
    }
    contentSettings = saved;
    memoryState.enabled = saved.memoryEnabled;
    appNotesState.enabled = saved.appNotesEnabled;
    contentSettingsLoaded = true;
    memoryNotice = { tone: "ok", key: "content.saved" };
    appNotesNotice = { tone: "ok", key: "content.saved" };
  } catch (error) {
    memoryNotice = {
      tone: "bad",
      key: "content.saveFailed",
      values: { error: String(error) },
    };
    appNotesNotice = memoryNotice;
  } finally {
    finishBusy();
    renderMemorySettings();
    renderAppNotes();
  }
}

async function clearMemory() {
  busy = true;
  memoryNotice = null;
  render(snapshot);
  try {
    memoryState = normalizeMemoryState(await invoke("memory_clear"));
    memoryNotice = { tone: "ok", key: "memory.cleared" };
  } catch (error) {
    memoryNotice = {
      tone: "bad",
      key: "memory.clearFailed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderMemorySettings();
  }
}

async function addAppNote() {
  const app = buttons.appNoteApp.value.trim();
  const note = buttons.appNoteText.value.trim();
  if (!app || !note) return;
  busy = true;
  appNotesNotice = null;
  render(snapshot);
  try {
    appNotesState = normalizeAppNotesState(await invoke("app_notes_add", { app, note }));
    buttons.appNoteText.value = "";
    appNotesNotice = { tone: "ok", key: "appNotes.added" };
  } catch (error) {
    appNotesNotice = {
      tone: "bad",
      key: "appNotes.saveFailed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderAppNotes();
  }
}

async function removeAppNotes(app) {
  busy = true;
  appNotesNotice = null;
  render(snapshot);
  try {
    appNotesState = normalizeAppNotesState(await invoke("app_notes_remove", { app }));
    appNotesNotice = { tone: "ok", key: "appNotes.removed" };
  } catch (error) {
    appNotesNotice = {
      tone: "bad",
      key: "appNotes.removeFailed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderAppNotes();
  }
}

async function clearAppNotes() {
  busy = true;
  appNotesNotice = null;
  render(snapshot);
  try {
    appNotesState = normalizeAppNotesState(await invoke("app_notes_clear"));
    appNotesNotice = { tone: "ok", key: "appNotes.cleared" };
  } catch (error) {
    appNotesNotice = {
      tone: "bad",
      key: "appNotes.clearFailed",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderAppNotes();
  }
}

async function refreshShortcutSettings() {
  try {
    const settings = await invoke("shortcut_settings_get");
    renderShortcutSettings(settings);
    shortcutSettingsLoaded = true;
    renderShortcutResult("", "");
  } catch (error) {
    shortcutSettingsLoaded = false;
    renderShortcutResult("bad", i18n.t("shortcuts.unavailable", { error }));
  }
  if (snapshot) render(snapshot);
}

async function saveShortcutSettings(settings) {
  busy = true;
  render(snapshot);
  try {
    const saved = await invoke("save_shortcut_settings", { settings });
    renderShortcutSettings(saved);
    shortcutSettingsLoaded = true;
    renderShortcutResult("ok", i18n.t("shortcuts.saved"));
  } catch (error) {
    renderShortcutResult("bad", i18n.t("shortcuts.saveFailed", { error }));
  } finally {
    busy = false;
    render(snapshot);
  }
}

function refreshHistoryForLanguage() {
  if (!historyLoaded || !snapshot?.features?.historyV2) return;
  renderHistoryList();
  renderRecentTasks();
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
  renderPlanningModel();
  renderLiveSetup();
  renderSttSetup();
  renderStartupRegistration();
  renderAbout();
  renderPrivacyPolicy();
  renderCapabilityReadiness();
  renderSafetySettings();
  renderMemorySettings();
  renderAppNotes();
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
    result.textContent = i18n.t(
      magpieStatus.restarted ? "models.configured" : "models.configuredPendingRestart",
      { model: magpieStatus.model },
    );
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

function disclosureIsCovered(next) {
  const recipients = Array.isArray(next.disclosureRecipients) ? next.disclosureRecipients : [];
  const accepted = new Set(
    Array.isArray(next.disclosureAcceptedRecipients) ? next.disclosureAcceptedRecipients : [],
  );
  return recipients.length > 0 && recipients.every((recipient) => accepted.has(recipient));
}

function renderDisclosureRecipients(list, next) {
  list.replaceChildren();
  const recipients = Array.isArray(next.disclosureRecipients) ? next.disclosureRecipients : [];
  for (const recipient of recipients) {
    const key = disclosureRecipientKeys[recipient];
    list.append(node("li", "", key ? i18n.t(key) : recipient));
  }
}

function disclosureStatus(next) {
  const accepted = Array.isArray(next.disclosureAcceptedRecipients)
    ? next.disclosureAcceptedRecipients
    : [];
  const covered = disclosureIsCovered(next);
  return {
    covered,
    key: covered
      ? "disclosure.status.approved"
      : accepted.length
        ? "disclosure.status.changed"
        : "disclosure.status.pending",
    tone: covered ? " result ok" : accepted.length ? " result bad" : "",
  };
}

function renderDisclosure(next) {
  renderDisclosureRecipients(byId("disclosure-recipients"), next);
  const status = byId("disclosure-status");
  const disclosure = disclosureStatus(next);
  status.textContent = i18n.t(disclosure.key);
  status.className = `muted${disclosure.tone}`;
}

function onboardingApproved(next) {
  return Boolean(
    next &&
      next.consented &&
      next.screenShared &&
      disclosureIsCovered(next),
  );
}

function onboardingStepIndex() {
  const index = onboardingOrder.indexOf(onboardingStatus.step);
  return index >= 0 ? index : 0;
}

function onboardingCapabilities(next) {
  return {
    tray: Boolean(next?.trayReady),
    webview: Boolean(next?.webview2Version),
    overlay: Boolean(!next?.features?.richOverlay || next?.overlayReady),
    shortcuts: Boolean(next?.shortcutsReady),
  };
}

function onboardingPermissionsReady(next) {
  return Object.values(onboardingCapabilities(next)).every(Boolean);
}

function renderOnboardingNotice() {
  const status = onboardingUi.consentStatus;
  status.className = "result";
  if (onboardingNotice) {
    status.textContent = i18n.t(onboardingNotice.key, onboardingNotice.values ?? {});
    status.classList.add(onboardingNotice.tone);
    return;
  }
  if (onboardingApproved(snapshot)) {
    status.textContent = i18n.t("onboarding.share.allowed");
    status.classList.add("ok");
  } else {
    status.textContent = "";
  }
}

function renderOnboarding() {
  const visible = onboardingVisible && !onboardingStatus.completed;
  onboardingUi.backdrop.hidden = !visible;
  if (!visible) return;

  const index = onboardingStepIndex();
  const step = onboardingOrder[index];
  if (step === "permissions" && !capabilityReadiness && !capabilityBusy) {
    void refreshCapabilityReadiness();
  }
  onboardingUi.stepLabel.textContent = i18n.t("onboarding.step", {
    current: index + 1,
    total: onboardingOrder.length,
  });
  onboardingUi.progress.replaceChildren(
    ...onboardingOrder.map((_, position) => {
      const item = node("span", position < index ? "done" : position === index ? "active" : "");
      item.setAttribute("aria-hidden", "true");
      return item;
    }),
  );
  for (const panel of onboardingUi.panels) {
    panel.hidden = panel.dataset.onboardingStep !== step;
  }

  onboardingUi.close.hidden = false;
  onboardingUi.back.hidden = index === 0;
  onboardingUi.back.disabled = busy;
  onboardingUi.next.hidden = step === "practice";
  onboardingUi.finish.hidden = step !== "practice";
  onboardingUi.finish.disabled =
    busy || !onboardingApproved(snapshot) || !onboardingPermissionsReady(snapshot);
  onboardingUi.next.disabled =
    busy ||
    (step === "share" && !onboardingApproved(snapshot)) ||
    (step === "permissions" && !onboardingPermissionsReady(snapshot));

  renderDisclosureRecipients(onboardingUi.recipients, snapshot);
  const disclosure = disclosureStatus(snapshot);
  onboardingUi.disclosureStatus.textContent = i18n.t(disclosure.key);
  onboardingUi.disclosureStatus.className = `muted${disclosure.tone}`;
  onboardingUi.allow.disabled = busy || onboardingApproved(snapshot);
  onboardingUi.deny.disabled = busy;
  renderOnboardingNotice();

  const capabilities = onboardingCapabilities(snapshot);
  const capabilityRows = [
    [onboardingUi.tray, capabilities.tray],
    [onboardingUi.webview, capabilities.webview],
    [onboardingUi.overlay, capabilities.overlay],
    [onboardingUi.shortcuts, capabilities.shortcuts],
  ];
  for (const [element, ready] of capabilityRows) {
    element.textContent = i18n.t(
      ready ? "onboarding.permissions.ready" : "onboarding.permissions.notReady",
    );
    element.className = `phase${ready ? " ready" : " waiting"}`;
  }
  const permissionsReady = onboardingPermissionsReady(snapshot);
  onboardingUi.permissionGate.textContent = i18n.t(
    permissionsReady
      ? "onboarding.permissions.gateReady"
      : "onboarding.permissions.gateBlocked",
  );
  onboardingUi.permissionGate.className = `result ${permissionsReady ? "ok" : "bad"}`;
  onboardingUi.recheck.disabled = busy;
  const talkShortcut = shortcutSettingsLoaded ? buttons.shortcutTalk.value.trim() : "";
  onboardingUi.talkShortcut.textContent = talkShortcut || DEFAULT_SHORTCUTS.talk;
}

function validateOnboardingStatus(value) {
  if (!value || typeof value.completed !== "boolean") {
    throw new Error("invalid onboarding status");
  }
  return {
    completed: value.completed,
    step: onboardingOrder.includes(value.step) ? value.step : "welcome",
  };
}

async function refreshOnboarding(showIncomplete = false) {
  try {
    onboardingStatus = validateOnboardingStatus(await invoke("onboarding_get"));
    if (showIncomplete && !onboardingStatus.completed) onboardingVisible = true;
  } catch (error) {
    onboardingVisible = false;
    onboardingNotice = {
      tone: "bad",
      key: "onboarding.error.load",
      values: { error: String(error) },
    };
  }
  renderOnboarding();
}

async function saveOnboardingStep(step) {
  busy = true;
  onboardingNotice = null;
  render(snapshot);
  try {
    onboardingStatus = validateOnboardingStatus(
      await invoke("onboarding_update", { step }),
    );
    onboardingVisible = !onboardingStatus.completed;
  } catch (error) {
    onboardingNotice = {
      tone: "bad",
      key: "onboarding.error.save",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderOnboarding();
  }
}

function advanceOnboarding() {
  const index = onboardingStepIndex();
  const step = onboardingOrder[index];
  if (step === "practice") return;
  if (step === "share" && !onboardingApproved(snapshot)) return;
  if (step === "permissions" && !onboardingPermissionsReady(snapshot)) return;
  return saveOnboardingStep(onboardingOrder[index + 1]);
}

function previousOnboarding() {
  const index = onboardingStepIndex();
  if (index <= 0) return;
  return saveOnboardingStep(onboardingOrder[index - 1]);
}

async function allowOnboardingDisclosure() {
  if (!snapshot?.disclosureRecipients?.length) {
    onboardingNotice = { tone: "bad", key: "onboarding.share.blocked" };
    renderOnboarding();
    return;
  }
  busy = true;
  onboardingNotice = null;
  render(snapshot);
  try {
    let current = snapshot;
    if (!current.consentRequired) current = await invoke("request_consent");
    current = await invoke("approve_consent");
    render(current);
    if (!onboardingApproved(current)) {
      throw new Error("recipient approval did not complete");
    }
    onboardingStatus = validateOnboardingStatus(
      await invoke("onboarding_update", { step: "permissions" }),
    );
    onboardingNotice = { tone: "ok", key: "onboarding.share.allowed" };
  } catch (error) {
    onboardingNotice = {
      tone: "bad",
      key: "onboarding.error.consent",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderOnboarding();
  }
}

async function denyOnboardingDisclosure() {
  busy = true;
  onboardingNotice = null;
  render(snapshot);
  try {
    render(await invoke("deny_consent"));
    onboardingNotice = { tone: "bad", key: "onboarding.share.denied" };
  } catch (error) {
    onboardingNotice = {
      tone: "bad",
      key: "onboarding.error.consent",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderOnboarding();
  }
}

async function recheckOnboardingPermissions() {
  busy = true;
  render(snapshot);
  try {
    render(await invoke("get_snapshot"));
    await refreshShortcutSettings();
    await refreshCapabilityReadiness(true);
  } finally {
    finishBusy();
    renderOnboarding();
  }
}

async function finishOnboarding() {
  if (!onboardingApproved(snapshot) || !onboardingPermissionsReady(snapshot)) return;
  busy = true;
  render(snapshot);
  try {
    onboardingStatus = validateOnboardingStatus(await invoke("onboarding_complete"));
    onboardingVisible = false;
    onboardingNotice = null;
    activatePane("home");
    requestAnimationFrame(() => byId("task-text").focus());
  } catch (error) {
    onboardingNotice = {
      tone: "bad",
      key: "onboarding.error.save",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderOnboarding();
  }
}

async function replayOnboarding() {
  busy = true;
  render(snapshot);
  try {
    onboardingStatus = validateOnboardingStatus(await invoke("onboarding_reset"));
    onboardingNotice = null;
    onboardingVisible = true;
  } catch (error) {
    onboardingNotice = {
      tone: "bad",
      key: "onboarding.error.save",
      values: { error: String(error) },
    };
  } finally {
    finishBusy();
    renderOnboarding();
  }
}

function syncAppliedSessionMode(next) {
  if (!next?.connected || !modeKeys[next.sessionMode]) return;
  appliedSessionMode = next.sessionMode;
  if (!busy && (!requestedSessionMode || requestedSessionMode === next.sessionMode)) {
    requestedSessionMode = null;
    buttons.sessionMode.value = next.sessionMode;
  }
}

function render(next) {
  if (!next || (snapshot && next.revision < snapshot.revision)) return;
  snapshot = next;
  syncAppliedSessionMode(next);
  if (next.commandBoxRequests > handledCommandBoxRequest) {
    handledCommandBoxRequest = next.commandBoxRequests;
    activatePane("home");
    requestAnimationFrame(() => {
      const input = byId("task-text");
      input.focus();
      input.select();
    });
  }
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

  renderDisclosure(next);
  const consent = byId("consent");
  if (next.screenShared) {
    consent.textContent = i18n.t(
      next.permissions?.screenShare ? "home.consent.sessionScope" : "home.consent.granted",
    );
    consent.className = "result ok";
  } else if (next.phase === "denied") {
    consent.textContent = i18n.t("home.consent.denied");
    consent.className = "result bad";
  } else if (next.consentRequired) {
    consent.textContent = i18n.t(
      disclosureIsCovered(next) ? "home.consent.pending" : "home.consent.recipientsChanged",
    );
    consent.className = "result";
  } else {
    consent.textContent = i18n.t("home.consent.notGranted");
    consent.className = "result";
  }

  byId("home-disclosure-card").hidden = !next.consentRequired;
  buttons.approve.disabled = busy || !next.consentRequired;
  buttons.deny.disabled = busy || !next.consentRequired;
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
  renderMicrophoneSettings();
  renderCurrentWork(next);
  renderCurrentAnswer(next);
  renderProviderHealth(next);
  renderRecentTasks();
  renderLiveSetup();
  renderHomePermissions(next);
  renderPermissions(next);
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
  const sessionRecovery = byId("session-recovery");
  sessionRecovery.hidden = !(next.consented && !next.connected && Boolean(next.sessionError));
  buttons.sessionRecoverySystem.disabled = busy;
  buttons.sessionRecoveryReconnect.disabled = busy;
  buttons.sessionConnect.disabled = busy || next.connected;
  buttons.sessionConnect.textContent = i18n.t(
    next.connected ? "home.connect.connected" : "home.connect.connect",
  );
  buttons.taskSubmit.disabled =
    busy || !next.connected || !next.consented || !byId("task-text").value.trim();
  buttons.shortcutSave.disabled = busy || !shortcutSettingsLoaded;
  buttons.shortcutReset.disabled = busy || !shortcutSettingsLoaded;
  renderBrainSettings();
  renderStartupRegistration();
  renderAbout();
  renderSafetySettings();
  renderMemorySettings();
  renderAppNotes();
  const confirmation = next.pendingConfirm;
  const confirmCard = byId("confirm-card");
  confirmCard.hidden = !confirmation;
  if (confirmation) {
    byId("confirm-summary").textContent = confirmation.summary;
    byId("confirm-countdown").textContent = i18n.t("confirm.countdown", {
      seconds: confirmation.countdownS,
    });
    buttons.confirmApprove.disabled = busy;
    buttons.confirmDeny.disabled = busy;
    if (renderedConfirmId !== confirmation.id) {
      renderedConfirmId = confirmation.id;
      confirmCard.scrollIntoView({ block: "center" });
    }
  } else {
    renderedConfirmId = null;
  }
  renderOnboarding();
}

function renderHomePermissions(next) {
  const settings = next.permissions ?? {};
  for (const [id, enabled] of [
    ["home-permission-screen", settings.screenShare],
    ["home-permission-microphone", settings.microphone],
    ["home-permission-drive", settings.drive],
    ["home-permission-live", settings.live],
  ]) {
    const state = byId(id);
    state.textContent = i18n.t(enabled ? "common.enabled" : "common.disabled");
    state.className = enabled ? "enabled" : "";
  }
  const hint = byId("home-permissions-hint");
  const needsDrive = buttons.sessionMode.value === "drive" && !next.driveConsented;
  hint.hidden = !needsDrive;
  hint.textContent = needsDrive ? i18n.t("home.permissions.driveNeeded") : "";
}

function permissionDraftFrom(next) {
  const settings = next.permissions ?? {};
  return {
    screenShare: Boolean(settings.screenShare),
    microphone: Boolean(settings.microphone),
    drive: Boolean(settings.drive),
    live: Boolean(settings.live),
  };
}

function renderPermissionsStatus(next) {
  const status = byId("permissions-status");
  if (permissionsNotice) {
    status.textContent = permissionsNotice.text;
    status.className = `result ${permissionsNotice.tone}`;
  } else {
    const covered = disclosureIsCovered(next);
    status.textContent = covered
      ? i18n.t("permissions.disclosureReady")
      : i18n.t("permissions.disclosurePending");
    status.className = covered ? "result ok" : "result";
  }
}

function renderPermissions(next) {
  if (!permissionsDraft) permissionsDraft = permissionDraftFrom(next);
  const settings = permissionsDraft;
  buttons.permissionScreen.checked = settings.screenShare;
  buttons.permissionMicrophone.checked = settings.microphone;
  buttons.permissionDrive.checked = settings.drive;
  buttons.permissionLive.checked = settings.live;
  for (const input of [
    buttons.permissionScreen,
    buttons.permissionMicrophone,
    buttons.permissionDrive,
    buttons.permissionLive,
  ]) {
    input.disabled = busy;
  }
  buttons.permissionsSave.disabled = busy;
  renderPermissionsStatus(next);
  byId("permissions-disclosure").textContent = (next.disclosureRecipients ?? []).join(" · ");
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
  let completed = false;
  busy = true;
  render(snapshot);
  try {
    render(await invoke(command));
    completed = true;
  } catch (error) {
    const consent = byId("consent");
    consent.textContent = i18n.t("common.failed", { action: name, error });
    consent.className = "result bad";
  } finally {
    finishBusy();
  }
  return completed;
}

buttons.homePermissionsOpen.addEventListener("click", () => {
  activatePane("permissions");
  requestAnimationFrame(() =>
    byId("permissions-card").scrollIntoView({ block: "start" }),
  );
});
buttons.approve.addEventListener("click", () =>
  action(i18n.t("home.disclosure.allow"), "approve_consent"),
);
buttons.deny.addEventListener("click", () =>
  action(i18n.t("home.disclosure.deny"), "deny_consent"),
);
buttons.quit.addEventListener("click", () => invoke("finish_poc", { code: 0 }));
buttons.minimizeToOrb.addEventListener("click", async () => {
  if (busy) return;
  try {
    await invoke("minimize_to_orb");
  } catch (error) {
    const message = i18n.t("orb.minimizeFailed", { error: String(error) });
    showSessionError(message);
    buttons.minimizeToOrb.title = message;
  }
});
  buttons.diagnosticCopy.addEventListener("click", copyDiagnosticReport);
buttons.privacyHome.addEventListener("click", () => activatePane("home"));
buttons.privacyTeaching.addEventListener("click", () => activatePane("teaching"));
buttons.historyRefresh.addEventListener("click", () => refreshHistory());
buttons.historySearch.addEventListener("input", (event) => {
  clearTimeout(historySearchTimer);
  historySearchTimer = setTimeout(() => refreshHistory(event.target.value), 180);
});
buttons.recentSeeAll.addEventListener("click", () => activatePane("history"));
buttons.brainAutoStart.addEventListener("change", saveBrainAutoStart);
buttons.brainRestart.addEventListener("click", restartLocalBrain);
buttons.startupRegistrationEnabled.addEventListener("change", saveStartupRegistration);
buttons.safetySave.addEventListener("click", saveSafetySettings);
buttons.safetyPointerTolerance?.addEventListener("change", savePointerTolerance);
buttons.ollamaStart?.addEventListener("click", startOllama);
buttons.ollamaPull?.addEventListener("click", pullOllamaVisionModel);
buttons.ollamaCancel?.addEventListener("click", cancelOllamaPull);
buttons.chatGptCheck?.addEventListener("click", refreshChatGptStatus);
buttons.chatGptLogin?.addEventListener("click", startChatGptSignIn);
buttons.chatGptCancel?.addEventListener("click", cancelChatGptSignIn);
buttons.updateCheck?.addEventListener("click", () => runUpdateAction("update_check"));
buttons.updateDownload?.addEventListener("click", () => runUpdateAction("update_download"));
buttons.updateInstall?.addEventListener("click", () => runUpdateAction("update_install"));
buttons.updateRollback?.addEventListener("click", () => runUpdateAction("update_rollback"));
buttons.updateDailyCheck?.addEventListener("change", saveUpdateDailyCheck);
buttons.onboardingDemoTask?.addEventListener("click", runDemoFirstTask);
buttons.onboardingInstantDemoTask?.addEventListener("click", runInstantDemoTask);
buttons.memoryEnabled.addEventListener("change", saveContentSettings);
buttons.appNotesEnabled.addEventListener("change", saveContentSettings);
buttons.memoryClear.addEventListener("click", clearMemory);
buttons.appNoteAdd.addEventListener("click", addAppNote);
buttons.appNotesClear.addEventListener("click", clearAppNotes);
buttons.appNoteText.addEventListener("keydown", (event) => {
  if (event.key === "Enter") addAppNote();
});
buttons.shortcutSave.addEventListener("click", () =>
  saveShortcutSettings({
    talk: buttons.shortcutTalk.value.trim(),
    stop: buttons.shortcutStop.value.trim() || null,
    open: buttons.shortcutOpen.value.trim() || null,
  }),
);
buttons.shortcutReset.addEventListener("click", () => saveShortcutSettings({ ...DEFAULT_SHORTCUTS }));
for (const input of [buttons.shortcutTalk, buttons.shortcutStop, buttons.shortcutOpen]) {
  input.addEventListener("keydown", (event) => {
    if (event.key === "Enter") buttons.shortcutSave.click();
  });
}
buttons.homeStop.addEventListener("click", async () => {
  if (busy) return;
  busy = true;
  currentWorkError = null;
  render(snapshot);
  let next;
  let failure;
  try {
    next = await invoke("stop_task");
  } catch (error) {
    failure = error;
  }
  busy = false;
  const pending = pendingBackendSnapshot;
  pendingBackendSnapshot = undefined;
  const latest =
    pending && (!next || pending.revision > next.revision) ? pending : (next ?? snapshot);
  render(latest);
  if (failure) {
    currentWorkError = i18n.t("currentWork.stoppingFailed", { error: failure });
    render(snapshot);
    showSessionError(currentWorkError);
  }
});
buttons.answerDismiss.addEventListener("click", async () => {
  if (busy) return;
  busy = true;
  render(snapshot);
  let next;
  let failure;
  try {
    next = await invoke("dismiss_current_answer");
  } catch (error) {
    failure = error;
  }
  busy = false;
  const pending = pendingBackendSnapshot;
  pendingBackendSnapshot = undefined;
  const latest =
    pending && (!next || pending.revision > next.revision) ? pending : (next ?? snapshot);
  render(latest);
  if (failure) {
    const result = byId("current-answer-result");
    result.hidden = false;
    result.className = "result bad";
    result.textContent = i18n.t("answer.dismissFailed", { error: failure });
  }
});
buttons.answerCopy.addEventListener("click", async () => {
  const answer = snapshot?.currentAnswer;
  if (!answer) return;
  const result = byId("current-answer-result");
  try {
    await navigator.clipboard.writeText(answer);
    result.hidden = false;
    result.className = "result ok";
    result.textContent = i18n.t("answer.copied");
  } catch (error) {
    result.hidden = false;
    result.className = "result bad";
    result.textContent = i18n.t("answer.copyFailed", { error });
  }
});
buttons.answerInsert.addEventListener("click", () => {
  const answer = snapshot?.currentAnswer;
  if (!answer) return;
  const result = byId("current-answer-result");
  if (buttons.answerInsert.disabled) {
    result.hidden = false;
    result.className = "result bad";
    result.textContent = i18n.t("answer.insertUnavailable");
    return;
  }
  const input = byId("task-text");
  input.value = answer;
  input.focus();
  render(snapshot);
  result.hidden = false;
  result.className = "result ok";
  result.textContent = i18n.t("answer.inserted");
});
buttons.answerInsertApp.addEventListener("click", async () => {
  const result = byId("current-answer-app-result");
  try {
    snapshot = await invoke("insert_current_answer");
    render(snapshot);
  } catch (error) {
    result.hidden = false;
    result.className = "result bad";
    result.textContent = i18n.t("answer.insertFailed");
  }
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
  const applied = await invoke("connect_session", settings);
  const effectiveMode = applied?.sessionMode ?? settings.mode;
  appliedSessionMode = modeKeys[effectiveMode] ? effectiveMode : settings.mode;
  requestedSessionMode = null;
  if (modeKeys[appliedSessionMode]) {
    buttons.sessionMode.value = appliedSessionMode;
  }
  if (applied) render(applied);
  return applied;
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
  requestedSessionMode = requestedMode;
  if (requestedMode === "drive" && !snapshot.driveConsented) {
    if (planningModelStatus?.provider !== "demo") {
      byId("session-error").hidden = true;
      render(snapshot);
      return;
    }
  }
  let failure = null;
  busy = true;
  render(snapshot);
  try {
    await connectFromControls();
  } catch (error) {
    failure = error;
    requestedSessionMode = null;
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
buttons.permissionsSave.addEventListener("click", async () => {
  busy = true;
  permissionsNotice = null;
  render(snapshot);
  try {
    const result = await invoke("save_permissions", {
      settings: {
        screenShare: buttons.permissionScreen.checked,
        microphone: buttons.permissionMicrophone.checked,
        drive: buttons.permissionDrive.checked,
        live: buttons.permissionLive.checked,
      },
    });
    permissionsDraft = null;
    permissionsNotice = { text: i18n.t("permissions.saved"), tone: "ok" };
    render(result);
  } catch (error) {
    const message = String(error);
    const needsDisclosure = message.includes("confirm the current data recipients");
    permissionsNotice = {
      text: needsDisclosure
        ? i18n.t("permissions.requiresDisclosure")
        : i18n.t("permissions.saveFailed", { error: message }),
      tone: "bad",
    };
    if (needsDisclosure) {
      try {
        render(await invoke("request_consent"));
      } catch {}
    }
  } finally {
    finishBusy();
  }
});
for (const input of [
  buttons.permissionScreen,
  buttons.permissionMicrophone,
  buttons.permissionDrive,
  buttons.permissionLive,
]) {
  input.addEventListener("change", (event) => {
    if (!permissionsDraft) permissionsDraft = permissionDraftFrom(snapshot);
    const draftKey = {
      "permission-screen": "screenShare",
      "permission-microphone": "microphone",
      "permission-drive": "drive",
      "permission-live": "live",
    }[event.currentTarget.id];
    permissionsDraft[draftKey] = event.currentTarget.checked;
    permissionsNotice = null;
    renderPermissionsStatus(snapshot);
  });
}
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

function sttProviderLabel(provider) {
  return i18n.t(`stt.provider.${provider}`);
}

function renderSttSetup(syncSelection = false) {
  if (!sttSettingsStatus?.settings) return;
  const { settings, keys = {}, local = {} } = sttSettingsStatus;
  const localAvailable = Boolean(local.available);
  const localOption = [...buttons.sttEngine.options].find((option) => option.value === "local");
  if (localOption) localOption.disabled = !localAvailable;
  const readyModels = (local.models ?? []).filter((model) => model.state?.kind === "ready");
  buttons.sttLocalModel.replaceChildren(
    ...(readyModels.length
      ? readyModels.map((model) => new Option(`${model.name} · ${model.size}`, model.spec))
      : [new Option(i18n.t("stt.localModel.noneReady"), "")]),
  );
  if (syncSelection) {
    const requested =
      settings.mode === "cloud"
        ? `cloud_${settings.provider}`
        : settings.mode === "local"
          ? "local"
          : "off";
    buttons.sttEngine.value = [...buttons.sttEngine.options].some(
      (option) => option.value === requested && !option.disabled,
    )
      ? requested
      : "off";
    buttons.sttLanguage.value = settings.language || "";
    if (readyModels.some((model) => model.spec === settings.localModel)) {
      buttons.sttLocalModel.value = settings.localModel;
    }
  }
  const cloud = settings.mode === "cloud";
  const localMode = buttons.sttEngine.value === "local";
  byId("stt-status").textContent = i18n.t(
    cloud ? "stt.status.cloud" : settings.mode === "local" ? "stt.status.local" : "stt.status.off",
  );
  const capability = local.capability ?? "notChecked";
  byId("stt-local-help").textContent = i18n.t(`stt.local.capability.${capability}`);
  byId("stt-local-panel").hidden = !localAvailable;
  byId("stt-local-model-row").hidden = !localMode;
  byId("stt-live-blocked").hidden = !localMode;
  renderLocalSpeechModels(local);
  buttons.sttSave.disabled = localMode && !buttons.sttLocalModel.value;
  const keyPanel = byId("stt-key-panel");
  keyPanel.hidden = !cloud;
  if (cloud) {
    byId("stt-key-label").textContent = sttProviderLabel(settings.provider);
    byId("stt-key-state").textContent = i18n.t(
      keys[settings.provider] ? "stt.key.configured" : "stt.key.notConfigured",
    );
    buttons.sttApiKey.placeholder = i18n.t("stt.key.placeholder", {
      provider: sttProviderLabel(settings.provider),
    });
  }
  const notice = byId("stt-notice");
  notice.hidden = !sttSettingsNotice;
  notice.className = `result ${sttSettingsNotice?.tone === "bad" ? "bad" : "ok"}`;
  notice.textContent = sttSettingsNotice
    ? i18n.t(sttSettingsNotice.key, sttSettingsNotice.values)
    : "";
}

function renderLocalSpeechModels(local) {
  const container = byId("stt-local-models");
  container.replaceChildren();
  if (!local.available) return;
  const working = local.working;
  for (const model of local.models ?? []) {
    const row = document.createElement("div");
    row.className = "local-speech-model";
    row.dataset.model = model.spec;

    const heading = document.createElement("div");
    heading.className = "local-speech-heading";
    const title = document.createElement("strong");
    title.textContent = model.name;
    const size = document.createElement("span");
    size.className = "phase";
    size.textContent = model.size;
    heading.append(title, size);

    const note = document.createElement("p");
    note.className = "copy";
    note.textContent = i18n.t(`stt.localModel.note.${model.spec}`);
    const state = document.createElement("p");
    const kind = model.state?.kind ?? "missing";
    state.className = kind === "failed" ? "result bad" : "copy";
    if (kind === "downloading") {
      state.textContent = i18n.t("stt.localModel.state.downloading", {
        progress: Math.round((model.state.progress ?? 0) * 100),
      });
    } else if (kind === "failed") {
      state.textContent = `${i18n.t("stt.localModel.state.failed")}: ${model.state.message}`;
    } else {
      state.textContent = i18n.t(`stt.localModel.state.${kind}`);
    }

    const actions = document.createElement("div");
    actions.className = "actions";
    const button = document.createElement("button");
    button.type = "button";
    if (working === model.spec) {
      button.textContent = i18n.t("stt.localModel.cancel");
      button.addEventListener("click", cancelLocalSpeechModel);
    } else if (kind === "ready") {
      button.textContent = i18n.t("stt.localModel.remove");
      button.disabled = Boolean(working);
      button.addEventListener("click", () => removeLocalSpeechModel(model.spec));
    } else {
      button.textContent = i18n.t("stt.localModel.install");
      button.disabled = Boolean(working);
      button.addEventListener("click", () => installLocalSpeechModel(model.spec));
    }
    actions.append(button);
    row.append(heading, note, state, actions);
    if (kind === "downloading") {
      const progress = document.createElement("progress");
      progress.max = 1;
      progress.value = model.state.progress ?? 0;
      progress.setAttribute("aria-label", model.name);
      row.append(progress);
    }
    container.append(row);
  }
}

function updateLocalSpeechModels(snapshot) {
  if (!sttSettingsStatus) return;
  sttSettingsStatus = {
    ...sttSettingsStatus,
    localAvailable: Boolean(snapshot.available),
    local: snapshot,
  };
  renderSttSetup();
}

function ensureLocalSpeechPolling() {
  if (localSpeechPollTimer) return;
  localSpeechPollTimer = setInterval(async () => {
    if (localSpeechPollBusy) return;
    localSpeechPollBusy = true;
    try {
      const local = await invoke("local_speech_models_get");
      updateLocalSpeechModels(local);
      if (!local.working) {
        clearInterval(localSpeechPollTimer);
        localSpeechPollTimer = null;
        await refreshSttSettings(false);
      }
    } catch (error) {
      sttSettingsNotice = {
        key: "common.failed",
        values: { action: i18n.t("stt.localModel.manage"), error: String(error) },
        tone: "bad",
      };
      renderSttSetup();
    } finally {
      localSpeechPollBusy = false;
    }
  }, 350);
}

async function installLocalSpeechModel(spec) {
  sttSettingsNotice = null;
  try {
    const local = await invoke("install_local_speech_model", { spec });
    updateLocalSpeechModels(local);
    ensureLocalSpeechPolling();
  } catch (error) {
    sttSettingsNotice = {
      key: "common.failed",
      values: { action: i18n.t("stt.localModel.install"), error: String(error) },
      tone: "bad",
    };
    renderSttSetup();
  }
}

async function cancelLocalSpeechModel() {
  try {
    const local = await invoke("cancel_local_speech_model");
    updateLocalSpeechModels(local);
    ensureLocalSpeechPolling();
  } catch (error) {
    sttSettingsNotice = {
      key: "common.failed",
      values: { action: i18n.t("stt.localModel.cancel"), error: String(error) },
      tone: "bad",
    };
    renderSttSetup();
  }
}

async function removeLocalSpeechModel(spec) {
  try {
    const local = await invoke("remove_local_speech_model", { spec });
    updateLocalSpeechModels(local);
    await refreshSttSettings(true);
  } catch (error) {
    sttSettingsNotice = {
      key: "common.failed",
      values: { action: i18n.t("stt.localModel.remove"), error: String(error) },
      tone: "bad",
    };
    renderSttSetup();
  }
}

async function refreshSttSettings(syncSelection = true) {
  try {
    sttSettingsStatus = await invoke("stt_settings_get");
    renderSttSetup(syncSelection);
  } catch (error) {
    sttSettingsNotice = {
      key: "common.failed",
      values: { action: i18n.t("stt.eyebrow"), error: String(error) },
      tone: "bad",
    };
    renderSttSetup(syncSelection);
  }
}

async function saveSttSettings() {
  const selected = buttons.sttEngine.value;
  const provider = selected.startsWith("cloud_") ? selected.slice("cloud_".length) : "openai";
  const settings = {
    mode: selected === "off" ? "off" : selected === "local" ? "local" : "cloud",
    provider,
    language: buttons.sttLanguage.value,
    localModel: buttons.sttLocalModel.value,
  };
  if (settings.mode === "local" && !settings.localModel) {
    sttSettingsNotice = { key: "stt.localModel.noneReady", tone: "bad" };
    renderSttSetup();
    return;
  }
  sttSettingsNotice = null;
  busy = true;
  render(snapshot);
  try {
    sttSettingsStatus = await invoke("save_stt_settings", { settings });
    sttSettingsNotice = { key: "stt.notice.saved", tone: "ok" };
  } catch (error) {
    sttSettingsNotice = {
      key: "common.failed",
      values: { action: i18n.t("stt.eyebrow"), error: String(error) },
      tone: "bad",
    };
    await refreshSttSettings(false);
  } finally {
    renderSttSetup(true);
    finishBusy();
  }
}

async function saveSttApiKey() {
  const provider = sttSettingsStatus?.settings?.provider;
  if (!provider || sttSettingsStatus?.settings?.mode !== "cloud") return;
  const apiKey = buttons.sttApiKey.value;
  buttons.sttApiKey.value = "";
  if (!apiKey.trim()) {
    sttSettingsNotice = { key: "stt.error.enterKey", tone: "bad" };
    renderSttSetup();
    return;
  }
  busy = true;
  render(snapshot);
  try {
    sttSettingsStatus = {
      ...sttSettingsStatus,
      keys: await invoke("save_stt_api_key", { provider, apiKey }),
    };
    sttSettingsNotice = { key: "stt.notice.keySaved", tone: "ok" };
  } catch (error) {
    sttSettingsNotice = {
      key: "common.failed",
      values: { action: i18n.t("stt.key.save"), error: String(error) },
      tone: "bad",
    };
  } finally {
    renderSttSetup();
    finishBusy();
  }
}

async function clearSttApiKey() {
  const provider = sttSettingsStatus?.settings?.provider;
  if (!provider || sttSettingsStatus?.settings?.mode !== "cloud") return;
  busy = true;
  render(snapshot);
  try {
    sttSettingsStatus = {
      ...sttSettingsStatus,
      keys: await invoke("clear_stt_api_key", { provider }),
    };
    sttSettingsNotice = { key: "stt.notice.keyCleared", tone: "ok" };
  } catch (error) {
    sttSettingsNotice = {
      key: "common.failed",
      values: { action: i18n.t("stt.key.clear"), error: String(error) },
      tone: "bad",
    };
  } finally {
    renderSttSetup();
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

buttons.sttSave.addEventListener("click", saveSttSettings);
buttons.sttKeySave.addEventListener("click", saveSttApiKey);
buttons.sttKeyClear.addEventListener("click", clearSttApiKey);
buttons.sttEngine.addEventListener("change", () => renderSttSetup());
buttons.sttLocalModel.addEventListener("change", () => {
  renderSttSetup();
});
buttons.speechEnabled.addEventListener("change", saveSpeechSettings);
buttons.speechEngine.addEventListener("change", saveSpeechSettings);
buttons.speechVoice.addEventListener("change", saveSpeechSettings);
buttons.microphoneSelect.addEventListener("change", () =>
  saveMicrophoneSelection(buttons.microphoneSelect.value),
);
buttons.microphoneRefresh.addEventListener("click", async () => {
  if (busy) return;
  busy = true;
  microphoneNotice = null;
  render(snapshot);
  try {
    await refreshMicrophoneSettings();
  } finally {
    finishBusy();
    renderMicrophoneSettings();
  }
});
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
byId("private-target").addEventListener("change", () => {
  if (snapshot?.connected && !busy) changeSessionMode();
});
byId("brain-url").addEventListener("input", updateConnectionHint);
buttons.capabilityRecheck.addEventListener("click", () => {
  void refreshCapabilityReadiness(true);
});
buttons.sessionRecoverySystem.addEventListener("click", () => {
  activatePane("system");
  byId("capability-readiness-card").scrollIntoView({ block: "start" });
});
buttons.sessionRecoveryReconnect.addEventListener("click", () => {
  buttons.sessionConnect.click();
});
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
    lastSubmittedTask = text;
  } catch (error) {
    byId("session-error").hidden = false;
    byId("session-error").textContent = String(error);
  } finally {
    finishBusy();
  }
});
buttons.providerHealthSettings.addEventListener("click", () => activatePane("models"));
buttons.providerHealthRetry.addEventListener("click", async () => {
  const health = snapshot?.providerHealth;
  const text = lastSubmittedTask;
  if (
    busy ||
    !health ||
    !health.retryable ||
    !text ||
    health.sequence <= lastRetriedProviderSequence
  ) {
    return;
  }
  lastRetriedProviderSequence = health.sequence;
  busy = true;
  render(snapshot);
  try {
    await invoke("submit_text", { text });
  } catch (error) {
    showSessionError(error);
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
    magpieStatus = {
      kind: "configured",
      model: result.model,
      restarted: result.restart_required === false,
    };
    await refreshPlanningModelSettings(true);
    await refreshPlanningReadiness();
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

onboardingUi.close.addEventListener("click", () => {
  onboardingVisible = false;
  onboardingNotice = null;
  renderOnboarding();
});
onboardingUi.back.addEventListener("click", previousOnboarding);
onboardingUi.next.addEventListener("click", advanceOnboarding);
onboardingUi.finish.addEventListener("click", finishOnboarding);
onboardingUi.allow.addEventListener("click", allowOnboardingDisclosure);
onboardingUi.deny.addEventListener("click", denyOnboardingDisclosure);
onboardingUi.recheck.addEventListener("click", recheckOnboardingPermissions);
onboardingUi.replay.addEventListener("click", replayOnboarding);

buttons.languageSelect.addEventListener("change", () => {
  i18n.setLocale(buttons.languageSelect.value);
});
buttons.magpieDetect.addEventListener("click", detectMagpie);
buttons.magpieApply.addEventListener("click", applyMagpie);
buttons.magpieModel.addEventListener("change", () => render(snapshot));
buttons.planningProviderSelect.addEventListener("change", () => {
  const provider = buttons.planningProviderSelect.value;
  planningDraft = {
    provider,
    model:
      planningProvider(provider)?.defaultModel ??
      (provider === "demo" ? "demo" : planningDraft.model),
  };
  planningModelNotice = null;
  renderPlanningModel();
  void refreshPlanningReadiness();
  void refreshChatGptStatus();
});
buttons.planningModelName.addEventListener("input", () => {
  planningDraft.model = buttons.planningModelName.value;
  planningModelNotice = null;
  renderPlanningModel();
});
buttons.planningModelSave.addEventListener("click", savePlanningModel);
buttons.planningReadinessCheck.addEventListener("click", refreshPlanningReadiness);
buttons.planningReadinessAction.addEventListener("click", runPlanningReadinessAction);
for (const [provider, view] of Object.entries(planningKeyViews)) {
  view.save.addEventListener("click", () => savePlanningModelKey(provider));
  view.clear.addEventListener("click", () => clearPlanningModelKey(provider));
}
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
renderStartupRegistration();
renderAbout();
renderPrivacyPolicy();
renderCapabilityReadiness();
renderSafetySettings();
renderMemorySettings();
renderAppNotes();
updateConnectionHint();
initializeSidebarControls();
try {
  const savedPane = localStorage.getItem("freefall-pane") || "home";
  const initialPane = paneMeta[savedPane] ? savedPane : "home";
  activatePane(initialPane, false);
  if (initialPane !== savedPane) localStorage.setItem("freefall-pane", initialPane);
} catch {
  activatePane("home", false);
}
refreshContentSettings();
refreshSafetySettings();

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
    await invoke("plugin:event|unlisten", {
      event: eventName,
      eventId,
    });
  };
}

async function subscribeBackendEvent(handler) {
  return subscribeTauriEvent("freefall-backend-event", handler);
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
  let unlistenNavigation = null;
  try {
    unlistenNavigation = await subscribeTauriEvent("freefall-navigate", (event) => {
      if (paneMeta[event.payload]) activatePane(event.payload);
    });
  } catch {}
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
    window.addEventListener(
      "beforeunload",
      () => {
        unlisten();
        unlistenNavigation?.();
      },
      { once: true },
    );
    backendEvents.mode = "subscribed";
    subscribed = true;
  } catch (error) {
    backendEvents.mode = "polling";
    backendEvents.error = String(error);
  }
  await refresh();
  await refreshAppVersion();
  await refreshShortcutSettings();
  await refreshBrainSettings();
  await refreshBrainRuntimeStatus();
  await refreshStartupRegistration();
  await refreshMicrophoneSettings();
  await refreshOnboarding(true);
  await refreshPlanningModelSettings(true);
  await refreshPlanningReadiness();
  await refreshPointerTolerance();
  await refreshOllamaStatus();
  await refreshChatGptStatus();
  await refreshUpdateState();
  await refreshLiveProviderSettings();
  await refreshSttSettings();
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

setInterval(() => {
  if (snapshot && !busy && activeTaskState(snapshot.currentTask)) {
    renderCurrentWork(snapshot);
  }
}, 1000);

start();
