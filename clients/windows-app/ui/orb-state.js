(function (root, factory) {
  const api = factory();
  if (typeof module === "object" && module.exports) {
    module.exports = api;
  }
  if (root) {
    root.FreefallOrbState = api;
  }
})(typeof globalThis !== "undefined" ? globalThis : this, function () {
  "use strict";

  const INACTIVE_LIVE_PHASES = new Set(["off", "failed", "stopping"]);

  function liveActive(phase) {
    return typeof phase === "string" && !INACTIVE_LIVE_PHASES.has(phase);
  }

  function taskActive(task) {
    return Boolean(task && (task.state === "active" || task.state === "queued"));
  }

  function classify(snapshot) {
    if (!snapshot) return "offline";
    if (snapshot.pendingConfirm) return "confirm";
    const livePhase = snapshot.live?.phase ?? "off";
    if (livePhase === "awaiting_consent") return "confirm";
    if (!snapshot.connected) return "offline";
    const liveOn = liveActive(livePhase);
    if (snapshot.voiceInputActive || (!liveOn && (snapshot.orbVoiceDown || snapshot.hotkeyDown))) {
      return "listening";
    }
    if (liveOn) {
      if (snapshot.live?.userActive) return "liveListening";
      if (snapshot.live?.agentActive) return "liveSpeaking";
      return "live";
    }
    if (taskActive(snapshot.currentTask)) return "working";
    if (snapshot.currentAnswer) return "reply";
    return "ready";
  }

  function messageKey(state) {
    switch (state) {
      case "confirm":
        return "orb.state.confirm";
      case "offline":
        return "orb.state.offline";
      case "listening":
        return "orb.state.listening";
      case "working":
        return "orb.state.working";
      case "reply":
        return "orb.state.reply";
      case "live":
        return "orb.state.live";
      case "liveListening":
        return "orb.state.liveListening";
      case "liveSpeaking":
        return "orb.state.liveSpeaking";
      default:
        return "orb.state.ready";
    }
  }

  return Object.freeze({
    INACTIVE_LIVE_PHASES,
    liveActive,
    taskActive,
    classify,
    messageKey,
  });
});
