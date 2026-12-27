"""A Drive `open` that worked is told to the planner, and a wrong name is
recoverable.

Windows acceptance 2026-12-27: `open "Notepad"` and `open
"https://github.com"` both ran and brought the app (or the page) forward, but
the planner repeated the same line turn after turn until the turn limit, so
the task ended as "max_turns" instead of done. The screenshot alone does not
say that the app the model asked for is the one now in front, so the brain
now says the open ran.

The second half: `open "WeChat"` on a machine whose WeChat shortcut is
`微信` ended the whole task ("command failed or denied"). An `open` posts no
pointer or keyboard events, so nothing moved and the model may try another
name: the refusal is recoverable in Drive too.
"""

from __future__ import annotations

import asyncio
import json
from io import BytesIO

import pytest
from PIL import Image

from brain_host import as_brain_host
from freefall.config import Config
from freefall.server import Hub
from freefall.server.session import HEADER
from ws_test_server import APP_OWNER_TOKEN, owner_fields, socket_dir, ws_connection

RAN = "Do not open it again"


class Planner:
    name = "fake:test"
    timing = None

    def __init__(self, turns):
        self.turns = list(turns)
        self.told: list[str] = []

    async def stream(self, messages, **kwargs):
        self.told.append("\n".join(str(m.content) for m in messages))
        i = len(self.told) - 1
        yield self.turns[i] if i < len(self.turns) else 'done "ok"\n'


def jpeg(color):
    buf = BytesIO()
    Image.new("RGB", (128, 96), color).save(buf, "JPEG")
    return buf.getvalue()


async def send(ws, kind, **data):
    await ws.send(json.dumps(dict(type=kind, data=data)))


async def run(mode, observed, monkeypatch, turns):
    """One task: the model opens something, then says done. The client
    answers the open with `observed`. Returns what the model was told."""
    as_brain_host(monkeypatch, "windows")
    planner = Planner(turns)
    monkeypatch.setattr("freefall.server.session.get_provider", lambda *a, **k: planner)
    monkeypatch.setenv("OPENAI_API_KEY", "test-key")
    hub = Hub(
        Config(provider="openai:gpt-6-luna", decider="local", stt="fake:search", app_response_timeout_s=0.3),
        owner_token=APP_OWNER_TOKEN,
    )
    seq = 0

    async def frame(ws, color):
        nonlocal seq
        seq += 1
        await ws.send(HEADER.pack(1, float(seq), seq) + jpeg(color))
        await send(ws, "media.frame.meta", seq=seq, display=7)
        await send(ws, "client.state", held=[], frontmost_app="Finder")

    with socket_dir() as tmp:
        async with ws_connection(hub.websocket, tmp + "/ws") as ws:
            await send(
                ws,
                "session.create",
                mode=mode,
                modes=["dry-run", "background", "drive"],
                drive_consent=True,
                **owner_fields(),
                displays=[dict(id=7, width_pt=64, height_pt=48, scale=2, origin=[0, 0])],
            )
            async with asyncio.timeout(3):
                while not hub.sessions:
                    await asyncio.sleep(0.01)
            await frame(ws, "white")
            s = next(iter(hub.sessions))
            await s.ring.wait_first()
            await send(ws, "input.text.append", text="open it")
            async with asyncio.timeout(10):
                while s.job is None:
                    await asyncio.sleep(0.01)
                while not s.job.done():
                    try:
                        event = json.loads(await asyncio.wait_for(ws.recv(), 0.05))
                    except TimeoutError:
                        continue
                    if event["type"] != "computer.commands":
                        continue
                    for c in event["data"]["cmds"]:
                        obs = observed if c["line"].startswith("open") else {"via": "noop"}
                        result = dict(cmd_id=c["cmd_id"], at=float(seq) + 0.5, ok=True, observed=obs)
                        await send(ws, "computer.command.results", results=[result])
                        await frame(ws, "white")
                await s.job
    return planner.told


def test_drive_open_of_an_app_says_it_ran(monkeypatch):
    told = asyncio.run(
        run("drive", {"via": "shell", "open": "app", "opened_app": "Notepad"}, monkeypatch, ['open "Notepad"\n', 'done "ok"\n'])
    )
    assert len(told) >= 2
    assert RAN not in told[0]
    assert 'open "Notepad" ran and brought Notepad to the front' in told[1]
    assert RAN in told[1]


def test_drive_open_of_a_link_says_it_ran(monkeypatch):
    told = asyncio.run(
        run("drive", {"via": "shell", "open": "url"}, monkeypatch, ['open "https://github.com"\n', 'done "ok"\n'])
    )
    assert len(told) >= 2
    assert 'open "https://github.com" ran and opened the link in the browser' in told[1]
    assert RAN in told[1]


def test_background_open_does_not_say_the_app_came_forward(monkeypatch):
    told = asyncio.run(
        run("background", {"via": "shell", "open": "app", "opened_app": "Safari"}, monkeypatch, ['open "Safari"\n', 'done "ok"\n'])
    )
    assert not any("to the front" in t for t in told)


def test_a_wrong_open_name_is_recoverable_in_drive(monkeypatch):
    """`open "WeChat"` on a machine where the shortcut is `微信`: the task
    stops on the refusal today. The model may try another name instead."""
    from freefall.server.dispatch import recoverable

    assert recoverable("open_not_found: WeChat", "drive")
    assert recoverable("open_not_found: WeChat", "background")
    # A refusal that may have moved the pointer or the keys still stops.
    assert recoverable("off_target_app", "drive") is None
    assert recoverable("no_target_app", "drive") is None
