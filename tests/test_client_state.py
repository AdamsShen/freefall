"""What the client reports about the machine (`client.state`).

The Windows client never sent this, so the brain could not tell which app
was in front (`_app_check`, which decides that an `open` really brought the
app forward), and the safety gate could not see a modifier the client was
still holding (`WireGate.reported_held`).

The brain reads the report, so these are the brain's side of the contract:
the app in front reaches the planner and the gate, and the held keys reach
the gate.
"""

import asyncio
import json

import pytest
from brain_host import as_brain_host
from freefall.server.dispatch import WireGate
from test_server import client, send


def test_the_app_in_front_reaches_the_planner_and_the_gate(monkeypatch):
    as_brain_host(monkeypatch, "windows")

    async def run():
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            await send(
                ws,
                "client.state",
                held=[],
                frontmost_app="Microsoft Edge",
                pointer={"x": 10, "y": 20},
            )
            await asyncio.sleep(0.05)
            # The brain knows which app is in front.
            assert s.state.get("frontmost_app") == "Microsoft Edge"
            brain = s.brain()
            assert brain.frontmost_app() == "Microsoft Edge"
            # And the safety gate sees the keys the client holds down.
            gate = WireGate(s, None)
            assert gate.reported_held() == set()
            await send(ws, "client.state", held=["control"], frontmost_app="Microsoft Edge")
            await asyncio.sleep(0.05)
            assert gate.reported_held() == {"control"}

    asyncio.run(run())


def test_a_report_without_an_app_in_front_says_nothing(monkeypatch):
    as_brain_host(monkeypatch, "windows")

    async def run():
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            await send(ws, "client.state", held=[], frontmost_app=None, pointer={"x": 1, "y": 1})
            await asyncio.sleep(0.05)
            assert s.state.get("frontmost_app") is None
            assert s.brain().frontmost_app() is None

    asyncio.run(run())


def test_a_report_never_revokes_drive(monkeypatch):
    # `client.state` carries the client's Drive consent. A report that
    # carried it wrongly would drop the session to dry-run under the user's
    # feet, so the report must leave the mode alone.
    as_brain_host(monkeypatch, "windows")

    async def run():
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            assert s.mode == "drive"
            await send(ws, "client.state", held=[], frontmost_app="记事本", pointer={"x": 1, "y": 1})
            await asyncio.sleep(0.05)
            assert s.mode == "drive", "the report dropped the Drive session"

    asyncio.run(run())


def test_a_malformed_held_list_is_refused(monkeypatch):
    as_brain_host(monkeypatch, "windows")

    async def run():
        async with client("drive", platform="windows", drive_consent=True) as (ws, s):
            # A report the gate cannot read counts as every modifier held, so
            # a malformed one is refused whole rather than half believed.
            with pytest.raises(ValueError):
                await s.receive(json.dumps({"type": "client.state", "data": {"held": ["control", 7]}}))

    asyncio.run(run())
