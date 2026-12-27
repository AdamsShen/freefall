"""The Windows app's speech-to-text key is independent of other model keys."""

import pytest

from freefall.audio.stt import DeepSeekTranscription, GeminiTranscription, make_stt
from freefall.audio.stt import OpenAITranscription
from freefall.config import Config


@pytest.mark.parametrize(
    ("spec", "vendor", "planner_env", "planner_key", "app_env", "stt_type"),
    [
        (
            "openai:gpt-4o-mini-transcribe",
            "openai",
            "OPENAI_API_KEY",
            "planner-key",
            "FREEFALL_APP_STT_OPENAI_API_KEY",
            OpenAITranscription,
        ),
        (
            "gemini:gemini-3.5-flash-lite",
            "gemini",
            "GEMINI_API_KEY",
            "planner-key",
            "FREEFALL_APP_STT_GEMINI_API_KEY",
            GeminiTranscription,
        ),
        (
            "deepseek:asr",
            "deepseek",
            "DEEPSEEK_API_KEY",
            "planner-key",
            "FREEFALL_APP_STT_DEEPSEEK_API_KEY",
            DeepSeekTranscription,
        ),
    ],
)
def test_stt_key_is_independent_of_the_planner_key(
    monkeypatch, spec, vendor, planner_env, planner_key, app_env, stt_type
):
    monkeypatch.setenv(planner_env, planner_key)
    monkeypatch.setenv(app_env, "stt-key")
    cfg = Config()

    assert cfg.api_key(vendor) == "planner-key"
    assert cfg.stt_api_key(vendor) == "stt-key"
    stt = make_stt(spec, cfg)
    assert isinstance(stt, stt_type)
    assert stt._key == "stt-key"


def test_stt_falls_back_to_the_existing_provider_key(monkeypatch):
    monkeypatch.setenv("OPENAI_API_KEY", "existing-key")
    monkeypatch.delenv("FREEFALL_APP_STT_OPENAI_API_KEY", raising=False)

    assert Config().stt_api_key("openai") == "existing-key"
