"""Live default, same-company fallback, and the full-duplex Live Interactions
backend (gemini-live-duplex-1), offline: a fake WebSocket stands in for Google."""

import array
import asyncio
import base64
import json
from io import BytesIO
from unittest.mock import AsyncMock

import pytest
from PIL import Image

from freefall.config import Config
from freefall.live import DEFAULT_LIVE, FALLBACKS, TOOLS, fallbacks, make_backend
from freefall.live import interactions as ia
from freefall.live.fake import FakeLiveBackend
from freefall.providers.base import ProviderError
from freefall.server.session import Session
from freefall.types import Frame

KEY = "synthetic-gemini-key-123"


class FakeSocket:
    """One WebSocket: records what the client sends, replays scripted frames."""

    def __init__(self, script=(), *, created=True, close_after=False):
        self.sent: list[dict] = []
        self.q: asyncio.Queue = asyncio.Queue()
        self.close_after = close_after
        if created:
            self.q.put_nowait(json.dumps({"event_type": "interaction.created", "interaction_id": "int_1"}))
        for ev in script:
            self.q.put_nowait(json.dumps(ev))
        if close_after:
            self.q.put_nowait(None)

    async def send(self, raw):
        self.sent.append(json.loads(raw))

    async def recv(self):
        item = await self.q.get()
        if item is None:
            from websockets.exceptions import ConnectionClosed
            from websockets.frames import Close

            raise ConnectionClosed(Close(1000, ""), None)
        return item

    def kinds(self):
        return [e["event_type"] for e in self.sent]


class Connector:
    """Stands in for websockets.connect: hands out the sockets in order."""

    def __init__(self, *sockets):
        self.sockets = list(sockets)
        self.calls: list[tuple[str, dict]] = []

    def __call__(self, url, **kw):
        self.calls.append((url, kw))
        sock = self.sockets.pop(0)

        class CM:
            async def __aenter__(self_inner):
                return sock

            async def __aexit__(self_inner, *a):
                return None

        return CM()


def backend(*sockets, model="gemini-live-duplex-1"):
    conn = Connector(*sockets)
    b = ia.GeminiInteractionsBackend(model, api_key=KEY, connector=conn)
    return b, conn


def pcm(n, value=1000):
    return array.array("h", [value] * n).tobytes()


def test_default_live_model_is_gemini_live_1():
    assert DEFAULT_LIVE == "gemini-live:gemini-live-1"
    assert Config().live_provider == "gemini-live:gemini-live-1"


def test_fallbacks_stay_with_the_same_company():
    assert fallbacks("gemini-live:gemini-live-1") == ("gemini-live:gemini-4-live",)
    assert fallbacks("gemini-duplex:gemini-live-duplex-1")[0] == "gemini-live:gemini-live-1"
    assert fallbacks("openai-realtime:gpt-realtime-2.1") == ()
    for alts in FALLBACKS.values():
        assert all(a.startswith("gemini-") for a in alts)  # Google only


def test_make_backend_builds_the_duplex_backend_and_needs_a_key(monkeypatch):
    monkeypatch.setenv("GEMINI_API_KEY", KEY)
    b = make_backend("gemini-duplex:gemini-live-duplex-1", Config(), silence_ms=300)
    assert isinstance(b, ia.GeminiInteractionsBackend) and b.name == "gemini-duplex:gemini-live-duplex-1"
    assert b.url == "wss://generativelanguage.googleapis.com/v1beta/interactions/live"
    monkeypatch.delenv("GEMINI_API_KEY")
    monkeypatch.delenv("GOOGLE_API_KEY", raising=False)
    with pytest.raises(ProviderError, match="GEMINI_API_KEY"):
        make_backend("gemini-duplex:gemini-live-duplex-1", Config())


def test_connect_creates_an_unstored_interaction_with_the_tools():
    async def run():
        sock = FakeSocket()
        b, conn = backend(sock)
        await b.connect("be brief", TOOLS)
        await b.close()
        create = sock.sent[0]
        assert create["event_type"] == "interaction.create"
        assert create["model"] == "gemini-live-duplex-1" and create["store"] is False
        assert create["system_instruction"] == "be brief"
        assert [t["name"] for t in create["tools"]] == [t.name for t in TOOLS]
        assert all(t["type"] == "function" for t in create["tools"])
        assert create["generation_config"]["audio_config"]["input_stream"] == "audio/pcm;rate=16000"
        assert KEY not in json.dumps(sock.sent)  # the key goes in a header only
        assert conn.calls[0][1]["additional_headers"] == {"x-goog-api-key": KEY}
        assert b.interaction_id == "int_1"
        assert sock.kinds()[-1] == "interaction.complete"

    asyncio.run(run())


def test_setup_error_is_reported_without_the_key():
    async def run():
        sock = FakeSocket(
            [{"event_type": "error", "error": {"code": "PERMISSION_DENIED", "message": f"bad {KEY}"}}], created=False
        )
        b, _ = backend(sock)
        with pytest.raises(ProviderError) as e:
            await b.connect("", TOOLS)
        assert "PERMISSION_DENIED" in str(e.value) and KEY not in str(e.value)

    asyncio.run(run())


def test_silence_keeps_the_audio_stream_unbroken():
    """The duplex model stalls and times out without continuous audio."""

    async def run():
        sock = FakeSocket()
        b, _ = backend(sock)
        await b.connect("", TOOLS)
        await asyncio.sleep(0.35)
        keep = [e for e in sock.sent if e["event_type"] == "input.audio.append"]
        assert len(keep) >= 2
        assert base64.b64decode(keep[0]["data"]) == bytes(3200)  # 100 ms of zero PCM at 16 kHz
        # While the mic streams, no zero PCM is mixed in.
        before = len(sock.sent)
        for _ in range(6):
            await b.send_audio(pcm(960), 24000)
            await asyncio.sleep(0.04)
        zeros = [
            e
            for e in sock.sent[before:]
            if e["event_type"] == "input.audio.append" and set(base64.b64decode(e["data"])) == {0}
        ]
        assert len(zeros) <= 1
        await b.close()

    asyncio.run(run())


def test_audio_is_resampled_to_16_khz():
    async def run():
        sock = FakeSocket()
        b, _ = backend(sock)
        await b.connect("", TOOLS)
        await b.send_audio(pcm(960), 24000)  # 40 ms at 24 kHz
        await b.close()
        audio = [
            e for e in sock.sent if e["event_type"] == "input.audio.append" and set(base64.b64decode(e["data"])) != {0}
        ]
        assert len(base64.b64decode(audio[0]["data"])) == 640 * 2

    asyncio.run(run())


def test_large_frames_are_scaled_to_1280_px():
    def jpeg(w, h):
        buf = BytesIO()
        Image.new("RGB", (w, h), (10, 20, 30)).save(buf, "JPEG")
        return buf.getvalue()

    async def run():
        sock = FakeSocket()
        b, _ = backend(sock)
        await b.connect("", TOOLS)
        assert await b.send_frame(Frame(jpeg(2560, 1600), 2560, 1600, 0.0))
        small = jpeg(640, 400)
        await b.send_frame(Frame(small, 640, 400, 1.0))
        await b.close()
        video = [e for e in sock.sent if e["event_type"] == "input.video.append"]
        assert video[0]["mime_type"] == "image/jpeg" and video[0]["stream_id"] == "screen"
        with Image.open(BytesIO(base64.b64decode(video[0]["data"]))) as im:
            assert im.size == (1280, 800)
        assert base64.b64decode(video[1]["data"]) == small

    asyncio.run(run())


def test_server_events_become_live_events():
    script = [
        {"event_type": "output.transcript.start", "transcript_id": "u1", "source": "user"},
        {"event_type": "output.transcript.delta", "transcript_id": "u1", "transcription_type": "interim", "text": "Op"},
        {"event_type": "output.transcript.delta", "transcript_id": "u1", "text": " Open Safari"},
        {"event_type": "output.transcript.stop", "transcript_id": "u1"},
        {"event_type": "output.transcript.start", "transcript_id": "m1", "source": "model"},
        {"event_type": "output.transcript.delta", "transcript_id": "m1", "text": " Opening Safari..."},
        {"event_type": "output.audio.append", "data": base64.b64encode(pcm(480)).decode()},
        {"event_type": "function_call", "call_id": "c1", "name": "act", "arguments": {"lines": ['click @"Safari"']}},
        {"event_type": "function_call", "call_id": "c2", "name": "find", "arguments": '{"target": "field"}'},
        {"event_type": "output.transcript.stop", "transcript_id": "m1"},
        {"event_type": "output.interrupted"},
        {"event_type": "error", "error": {"code": "RESOURCE_EXHAUSTED", "message": f"quota for {KEY}"}},
        {"event_type": "interaction.completed"},
    ]

    async def run():
        sock = FakeSocket(script)
        b, _ = backend(sock)
        await b.connect("", TOOLS)
        out = [ev async for ev in b.events()]
        await b.close()
        return out

    evs = asyncio.run(run())
    kinds = [e.kind for e in evs]
    assert kinds == [
        "activity",
        "transcript_in",
        "transcript_in",
        "activity",
        "transcript_out",
        "audio_out",
        "tool_call",
        "tool_call",
        "turn_complete",
        "interrupted",
        "error",
        "closed",
    ]
    assert evs[0].active and not evs[3].active
    assert evs[1].text == " Open Safari"  # interim text is skipped
    # The final transcript is the whole utterance, before the end of speech.
    assert evs[2].final and evs[2].text == " Open Safari"
    assert evs[6].call_id == "c1" and evs[6].args == {"lines": ['click @"Safari"']}
    assert evs[7].args == {"target": "field"}  # string arguments are parsed
    assert "RESOURCE_EXHAUSTED" in evs[10].text and KEY not in evs[10].text


def test_tool_results_and_text_turns():
    async def run():
        duplex_sock, live1_sock = FakeSocket(), FakeSocket()
        duplex, _ = backend(duplex_sock)
        live1, _ = backend(live1_sock, model="gemini-live-1")
        for b in (duplex, live1):
            await b.connect("", TOOLS)
            await b.send_tool_result("c1", "act", {"ok": True, "done": ["click 1 2 (ok)"]})
            await b.send_tool_result("c2", "act", {"ok": False, "error": "denied: risk"})
            await b.send_text("[Freefall note] task ended")
            await b.close()
        ok, bad = [e for e in duplex_sock.sent if e["event_type"] == "function_result"]
        assert ok == {
            "event_type": "function_result",
            "call_id": "c1",
            "name": "act",
            "result": {"ok": True, "done": ["click 1 2 (ok)"]},
        }
        assert bad["is_error"] is True
        # The duplex model takes no text turns; gemini-live-1 does.
        assert "input" not in duplex_sock.kinds() and duplex.dropped_text == 1
        assert [e for e in live1_sock.sent if e["event_type"] == "input"][0]["content"][0]["text"].startswith(
            "[Freefall"
        )

    asyncio.run(run())


def test_a_drained_stream_reattaches_to_the_same_interaction():
    async def run():
        first = FakeSocket([{"event_type": "interaction.requires_reconnection"}], close_after=True)
        second = FakeSocket(
            [{"event_type": "function_call", "call_id": "c9", "name": "say", "arguments": {"text": "hi"}}],
            created=False,
        )
        second.q.put_nowait(json.dumps({"event_type": "interaction.completed"}))
        # interaction.connected comes first on the new leg
        second.q._queue.appendleft(json.dumps({"event_type": "interaction.connected"}))
        b, conn = backend(first, second)
        await b.connect("", TOOLS)
        evs = [ev async for ev in b.events()]
        await b.close()
        assert second.sent[0] == {"event_type": "interaction.connect", "id": "int_1"}
        assert b.reconnects == 1 and len(conn.calls) == 2
        assert [e.kind for e in evs] == ["tool_call", "closed"]

    asyncio.run(run())


def test_cumulative_usage_becomes_deltas():
    async def run():
        sock = FakeSocket(
            [
                {
                    "event_type": "interaction.status_update",
                    "status": "idle",
                    "usage": {"input_tokens": 100, "output_tokens": 10},
                },
                {
                    "event_type": "interaction.status_update",
                    "status": "idle",
                    "usage": {"input_tokens": 150, "output_tokens": 30},
                },
                {"event_type": "interaction.completed"},
            ]
        )
        b, _ = backend(sock)
        await b.connect("", TOOLS)
        evs = [ev async for ev in b.events() if ev.kind == "usage"]
        await b.close()
        return [(e.usage.in_text, e.usage.out_text) for e in evs]

    assert asyncio.run(run()) == [(100, 10), (50, 20)]


def _session(owner=True, **cfg):
    s = Session(Config(provider="fake:scripted", decider="local", grounder="", **cfg))
    s.owner = owner
    s.emit = AsyncMock()
    return s


def test_live_start_falls_back_to_the_same_company(monkeypatch, capsys):
    monkeypatch.setitem(FALLBACKS, ("fake", "primary"), ("fake:fixture",))
    real_connect = FakeLiveBackend.connect

    async def connect(self, system, tools):
        if self.model == "primary":
            raise ProviderError("Gemini Live setup error: RESOURCE_EXHAUSTED")
        await real_connect(self, system, tools)

    monkeypatch.setattr(FakeLiveBackend, "connect", connect)

    async def run():
        s = _session()
        try:
            await s.live_start("fake:primary")
            assert s.live is not None and s.live.backend.name == "fake:fixture"
            on = [c for c in s.emit.await_args_list if c.args == ("live.state",)][-1]
            assert on.kwargs["on"] is True and on.kwargs["provider"] == "fake:fixture"
        finally:
            await s.close()

    asyncio.run(run())
    err = capsys.readouterr().err
    assert "RESOURCE_EXHAUSTED" in err and "using fake:fixture" in err


def test_live_start_reports_the_first_reason_when_every_model_fails(monkeypatch):
    monkeypatch.setitem(FALLBACKS, ("fake", "primary"), ("fake:second",))
    reasons = iter(["quota on primary", "quota on second"])

    async def connect(self, system, tools):
        raise ProviderError(next(reasons))

    monkeypatch.setattr(FakeLiveBackend, "connect", connect)

    async def run():
        s = _session()
        try:
            with pytest.raises(ValueError):
                await s.live_start("fake:primary")
            assert s.live is None
            off = s.emit.await_args
            assert off.kwargs["on"] is False and off.kwargs["provider"] == "fake:primary"
            assert "quota on primary" in off.kwargs["error"]
        finally:
            await s.close()

    asyncio.run(run())


def test_a_client_other_than_the_app_gets_only_allowed_fallbacks(monkeypatch, capsys):
    monkeypatch.setitem(FALLBACKS, ("fake", "fixture"), ("gemini-live:gemini-4-live",))
    # Without a key the Gemini fallback could never reach Google, even if tried.
    monkeypatch.delenv("GEMINI_API_KEY", raising=False)
    monkeypatch.delenv("GOOGLE_API_KEY", raising=False)

    async def connect(self, system, tools):
        raise ProviderError("down")

    monkeypatch.setattr(FakeLiveBackend, "connect", connect)

    async def run():
        s = _session(owner=False, live_provider="fake:fixture")
        try:
            with pytest.raises(ValueError):
                await s.live_start()
        finally:
            await s.close()

    asyncio.run(run())
    err = capsys.readouterr().err
    assert "(fake:fixture)" in err
    assert "gemini-4-live" not in err  # not in the brain's config: never tried


# ---- barge-in and a spoken stop on the full-duplex model --------------------
# gemini-live-duplex-1 sends no `interrupted` and cancels no tool calls, so the
# agent does both itself when the user starts talking (fake socket only).


def _duplex_agent(model="gemini-live-duplex-1", *, slow=True):
    from contextlib import contextmanager
    from types import SimpleNamespace

    from freefall.capture.ring import FrameRing
    from freefall.clock import SessionClock
    from freefall.live.agent import LiveAgent

    sock = FakeSocket()
    b, _ = backend(sock, model=model)
    started, release = asyncio.Event(), asyncio.Event()
    ran: list[list[str]] = []

    async def live_act(lines):
        ran.append(lines)
        started.set()
        if slow:
            await release.wait()  # a slow line: still running when the user talks
        return [f"{lines[-1]} (ok)"]

    @contextmanager
    def live_turn():
        yield True

    s = SimpleNamespace(
        ring=FrameRing(),
        clock=SessionClock(),
        live=None,
        emit=AsyncMock(),
        emit_media=AsyncMock(),
        live_act=live_act,
        live_turn=live_turn,
    )
    agent = LiveAgent(s, b, None, None, speak=True)
    agent._resolve_line = AsyncMock(side_effect=lambda line: (line, None))
    s.stop = AsyncMock(side_effect=lambda *a, **k: agent.cancel_tools())
    return agent, s, sock, started, ran


def _push(sock, *events):
    for ev in events:
        sock.q.put_nowait(json.dumps(ev))


async def _settle(n=20):
    for _ in range(n):
        await asyncio.sleep(0.005)


def _interrupts(s):
    return [c for c in s.emit.await_args_list if c.args == ("live.activity",) and c.kwargs.get("interrupted")]


def _results(sock):
    return {e["call_id"]: e["result"] for e in sock.sent if e["event_type"] == "function_result"}


VOICE = {"event_type": "output.audio.append", "data": base64.b64encode(pcm(48000)).decode()}  # 2 s of voice
USER_TALKS = {"event_type": "output.transcript.start", "transcript_id": "u2", "source": "user"}


def test_duplex_talking_over_the_agent_drops_its_voice_at_once():
    async def run():
        agent, s, sock, _, _ = _duplex_agent()
        await agent.start()
        try:
            _push(sock, VOICE)
            await _settle()
            assert s.emit_media.await_count == 1 and not _interrupts(s)
            _push(
                sock,
                USER_TALKS,
                {"event_type": "output.transcript.delta", "transcript_id": "u2", "text": "Stop the music"},
                {"event_type": "output.transcript.stop", "transcript_id": "u2"},
            )
            await _settle()
            # Genuine words, distinct from the agent's speech, confirm barge-in.
            assert len(_interrupts(s)) == 1 and agent.metrics.interrupts == 1
            calls = s.emit.await_args_list
            assert calls[0].args == ("live.activity",) and calls[0].kwargs.get("interrupted") is True
            assert calls[1].args == ("live.activity",) and calls[1].kwargs.get("active") is True
        finally:
            await agent.close()

    asyncio.run(run())


def test_duplex_user_speech_without_agent_voice_is_no_interrupt():
    async def run():
        agent, s, sock, _, _ = _duplex_agent()
        await agent.start()
        try:
            _push(sock, USER_TALKS)
            await _settle()
            assert not _interrupts(s)
        finally:
            await agent.close()

    asyncio.run(run())


def test_duplex_talking_over_a_running_tool_call_stops_it():
    async def run():
        agent, s, sock, started, ran = _duplex_agent()
        await agent.start()
        try:
            act = {"lines": ['click @"Safari"', 'click @"Address bar"']}
            _push(sock, {"event_type": "function_call", "call_id": "c1", "name": "act", "arguments": act})
            await asyncio.wait_for(started.wait(), 1)
            _push(sock, USER_TALKS)
            await _settle()
            # Stopped inside its first line: the second never ran, and the model is told why.
            assert ran == [['click @"Safari"']]
            assert _results(sock)["c1"] == {"ok": False, "error": "stopped: the user started talking over you"}
            assert not agent.tasks
        finally:
            await agent.close()

    asyncio.run(run())


def test_duplex_spoken_stop_stops_the_work_and_refuses_late_tool_calls():
    async def run():
        agent, s, sock, started, ran = _duplex_agent()
        await agent.start()
        try:
            _push(
                sock,
                USER_TALKS,
                {"event_type": "output.transcript.delta", "transcript_id": "u2", "text": "Stop."},
                {"event_type": "output.transcript.stop", "transcript_id": "u2"},
            )
            await _settle()
            s.stop.assert_awaited_once()
            assert _interrupts(s)
            # Duplex tool calls come seconds late: one for the earlier request never runs.
            media = s.emit_media.await_count
            _push(
                sock,
                VOICE,
                {
                    "event_type": "function_call",
                    "call_id": "late",
                    "name": "act",
                    "arguments": {"lines": ["press enter"]},
                },
            )
            await _settle()
            assert ran == [] and s.emit_media.await_count == media  # nor is its voice played
            assert _results(sock)["late"]["ok"] is False and "said stop" in _results(sock)["late"]["error"]
            # Once the user speaks again, tools run again.
            _push(
                sock,
                {"event_type": "output.transcript.start", "transcript_id": "u3", "source": "user"},
                {"event_type": "function_call", "call_id": "c2", "name": "act", "arguments": {"lines": ["press tab"]}},
            )
            await asyncio.wait_for(started.wait(), 1)
            assert ran == [["press tab"]]
        finally:
            await agent.close()

    asyncio.run(run())


def test_duplex_a_request_that_starts_with_stop_is_not_a_stop():
    async def run():
        agent, s, sock, _, _ = _duplex_agent()
        await agent.start()
        try:
            _push(
                sock,
                USER_TALKS,
                {"event_type": "output.transcript.delta", "transcript_id": "u2", "text": "Stop the timer"},
                {"event_type": "output.transcript.stop", "transcript_id": "u2"},
            )
            await _settle()
            s.stop.assert_not_awaited()
            assert not agent.heard_stop
        finally:
            await agent.close()

    asyncio.run(run())


def test_gemini_live_1_keeps_the_servers_own_interrupts():
    """gemini-live-1 on this protocol sends `interrupted` itself."""
    sock = FakeSocket()
    live1, _ = backend(sock, model="gemini-live-1")
    duplex, _ = backend(FakeSocket())
    assert duplex.full_duplex is True and live1.full_duplex is False


def test_user_activity_without_words_barges_in_after_confirm_window():
    async def run():
        from freefall.live.agent import LiveAgent

        agent, s, sock, _, _ = _duplex_agent()
        agent.barge_confirm_s = 0.05
        await agent.start()
        try:
            _push(sock, VOICE, USER_TALKS)
            await _settle(3)
            assert not _interrupts(s)
            await asyncio.sleep(0.08)
            await _settle()
            assert len(_interrupts(s)) == 1 and agent.metrics.interrupts == 1
        finally:
            await agent.close()

    asyncio.run(run())


def _echo_transcript(text, tid="e1"):
    return [
        {"event_type": "output.transcript.start", "transcript_id": tid, "source": "user"},
        {"event_type": "output.transcript.delta", "transcript_id": tid, "text": text},
        {"event_type": "output.transcript.stop", "transcript_id": tid},
    ]


def test_chinese_echo_of_agent_voice_does_not_cancel_act():
    """Windows is real: Gemini transcribes the agent's own Chinese reply as
    the user. It must not cancel `act`, show as a user turn, or stop work."""
    async def run():
        agent, s, sock, started, ran = _duplex_agent(slow=False)
        await agent.start()
        try:
            _push(
                sock,
                {"event_type": "output.transcript.start", "transcript_id": "m1", "source": "model"},
                {"event_type": "output.transcript.delta", "transcript_id": "m1", "text": "没问题，这就帮你打开微信。"},
                {"event_type": "output.transcript.stop", "transcript_id": "m1"},
                VOICE,
                {"event_type": "function_call", "call_id": "c1", "name": "act", "arguments": {"lines": ['click @"微信"', 'double @"微信"']}},
            )
            await asyncio.wait_for(started.wait(), 1)
            _push(sock, *_echo_transcript("没问题，就帮你打开微。", tid="e1"))
            await _settle()
            assert agent.metrics.echo_suppressed >= 1
            assert agent.metrics.interrupts == 0
            assert not _interrupts(s)
            assert not [c for c in s.emit.await_args_list if c.args == ("live.transcript",) and c.kwargs.get("role") == "user"]
            assert _results(sock).get("c1") == {"ok": True, "done": ['click @"微信" (ok)', 'double @"微信" (ok)']}
            assert agent.metrics.tool_calls_total == 1
            assert agent.metrics.tool_calls_ok == 1 and agent.metrics.tool_calls_failed == 0
        finally:
            await agent.close()

    asyncio.run(run())


def test_voice_activity_before_a_delayed_echo_transcript_does_not_cancel_act():
    """The real Windows event order has VAD first and transcription later.

    While the agent is speaking, its echoed voice can start the VAD timer
    before Google returns any words. The timer must not turn that unknown
    voice into a confirmed user interruption and cancel the running action.
    """
    async def run():
        agent, s, sock, started, release, ran = _slow_duplex_agent()
        agent.barge_confirm_s = 0.05
        await agent.start()
        try:
            _push(
                sock,
                {"event_type": "output.transcript.start", "transcript_id": "m1", "source": "model"},
                {"event_type": "output.transcript.delta", "transcript_id": "m1", "text": "好的，我马上为您打开浏览器。"},
                {"event_type": "output.transcript.stop", "transcript_id": "m1"},
                VOICE,
                {
                    "event_type": "function_call",
                    "call_id": "c1",
                    "name": "act",
                    "arguments": {"lines": ['open "msedge"']},
                },
            )
            await asyncio.wait_for(started.wait(), 1)

            # The microphone hears the speaker before transcription catches up.
            _push(sock, USER_TALKS)
            await asyncio.sleep(0.08)
            await _settle()
            assert not _interrupts(s)
            assert agent.metrics.interrupts == 0
            assert _results(sock) == {}
            assert len(ran) == 1

            _push(sock, *_echo_transcript("好的，我马上为您打开浏览器。", tid="e1"))
            await _settle()
            assert agent.metrics.echo_suppressed >= 1
            assert not _interrupts(s)
            assert _results(sock) == {}

            release.set()
            await _settle()
            assert _results(sock)["c1"]["ok"] is True
            assert len(ran) == 1
        finally:
            release.set()
            await agent.close()

    asyncio.run(run())


def _slow_duplex_agent():
    """The standard full-duplex fake, with its action-release event exposed."""
    from contextlib import contextmanager
    from types import SimpleNamespace

    from freefall.capture.ring import FrameRing
    from freefall.clock import SessionClock
    from freefall.live.agent import LiveAgent

    sock = FakeSocket()
    b, _ = backend(sock)
    started, release = asyncio.Event(), asyncio.Event()
    ran: list[list[str]] = []

    async def live_act(lines):
        ran.append(lines)
        started.set()
        await release.wait()
        return [f"{lines[-1]} (ok)"]

    @contextmanager
    def live_turn():
        yield True

    s = SimpleNamespace(
        ring=FrameRing(),
        clock=SessionClock(),
        live=None,
        emit=AsyncMock(),
        emit_media=AsyncMock(),
        live_act=live_act,
        live_turn=live_turn,
    )
    agent = LiveAgent(s, b, None, None, speak=True)
    agent._resolve_line = AsyncMock(side_effect=lambda line: (line, None))
    s.stop = AsyncMock(side_effect=lambda *a, **k: agent.cancel_tools())
    return agent, s, sock, started, release, ran


def test_playback_delay_is_included_when_deciding_whether_the_agent_is_audible():
    from freefall.live.agent import ECHO_TAIL_S, PLAYBACK_SLACK_S

    agent, _, _, _, _ = _duplex_agent()
    agent.playing_until = 10.0

    assert agent._agent_audible(10.0 + PLAYBACK_SLACK_S + ECHO_TAIL_S - 0.01)
    assert not agent._agent_audible(10.0 + PLAYBACK_SLACK_S + ECHO_TAIL_S + 0.01)


def test_echo_stop_word_does_not_stop_the_session():
    async def run():
        agent, s, sock, _, _ = _duplex_agent()
        await agent.start()
        try:
            _push(
                sock,
                {"event_type": "output.transcript.start", "transcript_id": "m2", "source": "model"},
                {"event_type": "output.transcript.delta", "transcript_id": "m2", "text": " Stop, I am here."},
                {"event_type": "output.transcript.stop", "transcript_id": "m2"},
                VOICE,
            )
            await _settle()
            _push(sock, *_echo_transcript("Stop, I am here.", tid="e2"))
            await _settle()
            assert agent.metrics.echo_suppressed >= 1
            assert not agent.heard_stop
            s.stop.assert_not_awaited()
        finally:
            await agent.close()

    asyncio.run(run())


def test_genuine_user_speech_still_interrupts_and_cancels_act():
    async def run():
        from freefall.live.agent import BARGED_IN

        agent, s, sock, started, ran = _duplex_agent()
        await agent.start()
        try:
            _push(
                sock,
                {"event_type": "output.transcript.start", "transcript_id": "m3", "source": "model"},
                {"event_type": "output.transcript.delta", "transcript_id": "m3", "text": "让我看看桌面，找找微信在哪。"},
                {"event_type": "output.transcript.stop", "transcript_id": "m3"},
                VOICE,
                {"event_type": "function_call", "call_id": "c2", "name": "act", "arguments": {"lines": ['click @"微信"']}},
            )
            await asyncio.wait_for(started.wait(), 1)
            _push(sock, *_echo_transcript("不对，打开浏览器。", tid="e3"))
            await _settle()
            assert agent.metrics.echo_suppressed == 0
            assert _results(sock)["c2"] == {"ok": False, "error": BARGED_IN}
            assert ran == [['click @"微信"']]
        finally:
            await agent.close()

    asyncio.run(run())


def test_windows_gemini_backend_uses_client_managed_barge_in():
    """The Bidi backend must not let echoed speaker audio cancel generation
    server-side; it sends voice activity/transcripts for LiveAgent to verify."""
    from freefall.live.gemini import GeminiLiveBackend
    from freefall.providers.gemini_live import build_setup_message

    b = GeminiLiveBackend(api_key="k")
    setup = build_setup_message(b.model, b.config, system_instruction="sys", tools=TOOLS)
    assert b.full_duplex is True
    assert setup["setup"]["realtimeInputConfig"]["activityHandling"] == "NO_INTERRUPTION"
    assert "inputAudioTranscription" in setup["setup"]


@pytest.mark.parametrize(
    ("reply", "utterance"),
    [("这就帮你打开微信。", "打开 GitHub"), ("打开微信", "打开微博")],
)
def test_short_new_target_is_not_mistaken_for_chinese_playback_echo(reply, utterance):
    async def run():
        from freefall.live.base import LiveEvent

        agent, s, _, _, _ = _duplex_agent()
        try:
            await agent._on_event(LiveEvent("transcript_out", text=reply))
            await agent._on_event(LiveEvent("audio_out", audio=pcm(48000)))
            await agent._on_event(LiveEvent("activity", active=True))
            await agent._on_event(LiveEvent("transcript_in", text=utterance, final=True))
            user_lines = [
                c.kwargs["text"]
                for c in s.emit.await_args_list
                if c.args == ("live.transcript",) and c.kwargs.get("role") == "user"
            ]
            assert user_lines == [utterance]
            assert agent.metrics.echo_suppressed == 0
            assert agent.metrics.barge_ins == 1
        finally:
            await agent.close()

    asyncio.run(run())


def test_user_can_repeat_a_command_once_playback_and_echo_tail_end():
    async def run():
        from freefall.live.base import LiveEvent
        from freefall.live.agent import ECHO_TAIL_S, PLAYBACK_SLACK_S

        agent, s, _, _, _ = _duplex_agent()
        try:
            await agent._on_event(LiveEvent("transcript_out", text="打开微信"))
            # Audio has finished, but its transcript is still in the six-second history.
            # Account for the client playback delay before the user repeats it.
            agent.playing_until = s.clock.now() - PLAYBACK_SLACK_S - ECHO_TAIL_S - 0.01
            await agent._on_event(LiveEvent("transcript_in", text="打开微信", final=True))
            user_lines = [
                c.kwargs["text"]
                for c in s.emit.await_args_list
                if c.args == ("live.transcript",) and c.kwargs.get("role") == "user"
            ]
            assert user_lines == ["打开微信"]
            assert agent.metrics.echo_suppressed == 0
        finally:
            await agent.close()

    asyncio.run(run())


@pytest.mark.parametrize(
    ("reply", "echoed"),
    [
        # The agent's own sentence heard again with a word or two lost by the
        # speech recognizer. It is the agent's voice, not the user: it must
        # not interrupt the agent's own work.
        ("没问题，这就帮你打开微信。", "没问题，就帮你打开微。"),
        ("没问题，这就帮你打开微信。", "没问题，这就帮你开微信"),
        ("没问题，这就帮你打开微信。", "没问题这就帮你打开微信"),
        ("没问题，这就帮你打开微信。", "好的没问题，这就帮你打开微信"),
    ],
)
def test_a_truncated_echo_of_the_agents_own_sentence_is_still_an_echo(reply, echoed):
    async def run():
        from freefall.live.base import LiveEvent

        agent, s, _, _, _ = _duplex_agent()
        try:
            await agent._on_event(LiveEvent("transcript_out", text=reply))
            await agent._on_event(LiveEvent("audio_out", audio=pcm(48000)))
            await agent._on_event(LiveEvent("activity", active=True))
            await agent._on_event(LiveEvent("transcript_in", text=echoed, final=True))
            user_lines = [
                c.kwargs["text"]
                for c in s.emit.await_args_list
                if c.args == ("live.transcript",) and c.kwargs.get("role") == "user"
            ]
            assert user_lines == []
            assert agent.metrics.echo_suppressed == 1
            assert agent.metrics.barge_ins == 0
        finally:
            await agent.close()

    asyncio.run(run())


@pytest.mark.parametrize(
    ("reply", "utterance"),
    [
        # A short command that starts with the same words as the agent's
        # sentence is the user speaking, not the agent's voice again.
        ("没问题，这就帮你打开微信。", "打开微软"),
        ("没问题，这就帮你打开微信。", "打开记事本"),
        ("没问题，这就帮你打开微信。", "打开 Edge"),
    ],
)
def test_a_short_command_inside_the_agents_words_is_not_an_echo(reply, utterance):
    async def run():
        from freefall.live.base import LiveEvent

        agent, s, _, _, _ = _duplex_agent()
        try:
            await agent._on_event(LiveEvent("transcript_out", text=reply))
            await agent._on_event(LiveEvent("audio_out", audio=pcm(48000)))
            await agent._on_event(LiveEvent("activity", active=True))
            await agent._on_event(LiveEvent("transcript_in", text=utterance, final=True))
            user_lines = [
                c.kwargs["text"]
                for c in s.emit.await_args_list
                if c.args == ("live.transcript",) and c.kwargs.get("role") == "user"
            ]
            assert user_lines == [utterance]
            assert agent.metrics.echo_suppressed == 0
            assert agent.metrics.barge_ins == 1
        finally:
            await agent.close()

    asyncio.run(run())
