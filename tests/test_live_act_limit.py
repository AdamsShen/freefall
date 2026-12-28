"""A Live act call over the line limit is refused whole: it never runs a prefix
and then reports success. Contributed by jiangjiangshishi123 (public #1118)."""

import asyncio
from contextlib import contextmanager
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest

from freefall.capture.ring import FrameRing
from freefall.clock import SessionClock
from freefall.live.agent import (
    ACT_LINE_LIMIT,
    LIVE_PROMPT,
    OPEN_DEDUPE_S,
    TOOLS,
    WINDOWS_OPEN_TARGETS,
    LiveAgent,
)
from freefall.live.base import LiveEvent
from freefall.live.fake import FakeLiveBackend


def recording_agent():
    """An agent whose session records every line sent and every turn taken."""
    act = AsyncMock(return_value=["press tab (ok)"])
    turns: list[str] = []

    @contextmanager
    def live_turn():
        turns.append("taken")
        yield True

    session = SimpleNamespace(ring=FrameRing(), clock=SessionClock(), live_act=act, live_turn=live_turn)
    agent = LiveAgent(session, FakeLiveBackend(), None, None)
    resolve = AsyncMock(side_effect=lambda line: (line, None))
    agent._resolve_line = resolve
    return agent, act, turns, resolve


def test_the_limit_is_twelve_and_the_model_is_told():
    assert ACT_LINE_LIMIT == 12
    act = next(t for t in TOOLS if t.name == "act")
    assert f"at most {ACT_LINE_LIMIT}" in act.parameters["properties"]["lines"]["description"]


def test_live_agent_is_told_to_open_apps_with_the_act_tool():
    act = next(t for t in TOOLS if t.name == "act")
    assert 'open "App or folder"' in LIVE_PROMPT
    assert "call `act` with `open" in LIVE_PROMPT
    assert 'open "app, folder, or URL"' in act.description


def test_windows_live_targets_resolve_the_browser_and_wechat_names():
    assert 'open "browser"' in WINDOWS_OPEN_TARGETS
    assert "never explorer or File Explorer" in WINDOWS_OPEN_TARGETS
    assert 'open "WeChat"' in WINDOWS_OPEN_TARGETS


def test_live_agent_is_told_to_match_the_users_language_and_answer_the_actual_request():
    assert "Reply in the language of the user's latest actual request" in LIVE_PROMPT
    assert "If the user speaks Chinese, reply in Chinese, not English" in LIVE_PROMPT
    assert "Do not treat your own voice, background speech, or a screen change as a user request" in LIVE_PROMPT
    assert "never guess words that are missing or still being spoken" in LIVE_PROMPT


@pytest.mark.parametrize("multiline", [False, True])
@pytest.mark.parametrize("count", [13, 20])
def test_oversized_act_is_refused_before_any_line_is_sent(count, multiline):
    # Condition 1: no turn taken, no target looked up, nothing reaches the screen.
    agent, act, turns, resolve = recording_agent()
    lines = ["press tab"] * count
    result = asyncio.run(agent.tool_act("\n\n".join(lines) if multiline else lines))
    assert result["ok"] is False and result["done"] == []
    assert turns == []
    resolve.assert_not_awaited()
    act.assert_not_awaited()


@pytest.mark.parametrize("count", [13, 20])
def test_oversized_act_refusal_says_how_many_lines_are_allowed(count):
    # Condition 2: the refusal names the limit, not the size of the request.
    agent, _act, _turns, _resolve = recording_agent()
    result = asyncio.run(agent.tool_act(["press tab"] * count))
    assert result["error"] == f"act accepts at most {ACT_LINE_LIMIT} lines. No lines ran."
    assert str(count) not in result["error"]


@pytest.mark.parametrize("multiline", [False, True])
def test_a_batch_at_the_limit_runs_every_line(multiline):
    agent, act, turns, _resolve = recording_agent()
    lines = ["press tab"] * ACT_LINE_LIMIT
    result = asyncio.run(agent.tool_act("\n\n".join(lines) if multiline else lines))
    assert result == {"ok": True, "done": ["press tab (ok)"] * ACT_LINE_LIMIT}
    assert act.await_count == ACT_LINE_LIMIT
    assert turns == ["taken"]


def test_redelivered_oversized_call_never_runs_a_prefix():
    async def run():
        agent, act, turns, _resolve = recording_agent()
        event = LiveEvent("tool_call", name="act", call_id="a", args={"lines": ["press tab"] * 13})
        await agent._on_event(event)
        await asyncio.gather(*list(agent.tasks))
        await agent._on_event(event)
        await asyncio.gather(*list(agent.tasks))
        first, retry = agent.backend.results
        assert first == retry and not first[1]["ok"] and first[1]["done"] == []
        act.assert_not_awaited()
        assert turns == []
        corrected = await agent.tool_act(["press tab"])
        assert corrected["ok"]
        act.assert_awaited_once_with(["press tab"])

    asyncio.run(run())


def test_waiting_for_a_reply_does_not_extend_the_checked_batch():
    agent, act, _turns, _resolve = recording_agent()
    lines = ["press tab"] * ACT_LINE_LIMIT

    async def acknowledge(_):
        lines.append("press right")
        return ["press tab (ok)"]

    act.side_effect = acknowledge
    reply = asyncio.run(agent.tool_act(lines))
    assert reply["ok"] and len(reply["done"]) == act.await_count == ACT_LINE_LIMIT


def test_one_spoken_open_is_not_executed_twice_by_a_repeated_model_call():
    async def run():
        agent, act, _turns, _resolve = recording_agent()
        now = [10.0]
        agent.s.clock = SimpleNamespace(now=lambda: now[0])
        act.return_value = ["open browser (ok)"]

        first = await agent.tool_act(['open "browser"'])
        second = await agent.tool_act(['open "浏览器"'])

        assert first == second == {"ok": True, "done": ["open browser (ok)"]}
        assert act.await_count == 1

    asyncio.run(run())


def test_a_later_open_is_not_swallowed_by_the_dedupe_window():
    async def run():
        agent, act, _turns, _resolve = recording_agent()
        now = [10.0]
        agent.s.clock = SimpleNamespace(now=lambda: now[0])
        act.return_value = ["open browser (ok)"]

        await agent.tool_act(['open "browser"'])
        now[0] += OPEN_DEDUPE_S + 0.1
        await agent.tool_act(['open "browser"'])

        assert act.await_count == 2

    asyncio.run(run())
