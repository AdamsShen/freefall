"""The `client_state` control op: what the brain last heard from the client.

The Windows client sends `client.state` (the app in front, the keys it
holds, the pointer). The brain keeps it in `session.state`. This op reads
that back, so a caller can see whether the report arrived at all, and how
old it is. It is read-only: it never changes the session.
"""

from __future__ import annotations

import asyncio
import json

from freefall.config import Config
from freefall.server import Hub
from freefall.server.session import HEADER
from ws_test_server import APP_OWNER_TOKEN, owner_fields, socket_dir, ws_connection


async def send(ws, kind, **data):
    await ws.send(json.dumps(dict(type=kind, data=data)))


async def run():
    hub = Hub(Config(), owner_token=APP_OWNER_TOKEN)
    with socket_dir() as tmp:
        async with ws_connection(hub.websocket, tmp + "/ws") as ws:
            await send(
                ws,
                "session.create",
                mode="drive",
                modes=["dry-run", "background", "drive"],
                drive_consent=True,
                **owner_fields(),
            )
            await ws.send(HEADER.pack(1, 1.0, 1))
            await send(ws, "media.frame.meta", seq=1, display=1)

            async with asyncio.timeout(3):
                while not hub.sessions:
                    await asyncio.sleep(0.01)
            s = next(iter(hub.sessions))

            # Before any report the brain knows nothing.
            before = await s.call("client_state")
            assert before["state"] == {}, before
            assert before["age_s"] is None, before

            await send(ws, "client.state", held=["ctrl"], frontmost_app="Weixin")
            await asyncio.sleep(0.05)

            after = await s.call("client_state")
            assert after["state"]["frontmost_app"] == "Weixin", after
            assert after["state"]["held"] == ["ctrl"], after
            assert after["age_s"] is not None, after


def test_the_client_state_op_reports_what_the_client_last_sent():
    asyncio.run(run())
