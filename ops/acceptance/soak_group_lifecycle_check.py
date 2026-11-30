"""Two actual Qt clients verify isolated group mute, role and clear behavior."""

import asyncio
from contextlib import closing
from pathlib import Path
import sqlite3
import sys
import tempfile
import time

from desktop import Desktop
from fixture import fixture
from soak_group_lifecycle import GROUP_ROLES, GROUP_TITLE, group_plan, group_slot, reconcile_group


async def run(probe):
    async with fixture() as (db, _login, a, _b, direct, _pid):
        group = (await a.ok("create_group", title=GROUP_TITLE, members=[2]))["conversation"]
        url = f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws"
        plan = group_plan([{"actor": GROUP_ROLES[role], "user": user, "lifecycle_group": group}
                          for role, user in (("owner", 1), ("member", 2))], 123)
        evidence = {}

        def record_for(role):
            def record(event, **fields):
                if event in evidence:
                    raise ValueError(f"duplicate {event}")
                evidence[event] = dict(actor=GROUP_ROLES[role], **fields)
                print(event, flush=True)
            return record

        with tempfile.TemporaryDirectory(prefix="chat-group-cycle-") as scratch:
            path = Path(scratch)
            owner, member = Desktop(), Desktop()
            try:
                for ui, name, user in ((owner, "a", 1), (member, "b", 2)):
                    await ui.start(probe, path / name, url, name, user, "pass", platform="offscreen")
                    await ui.wait("select", lambda r: r["ok"], conv=direct)
                for phase in ("mute", "clear"):
                    deadline = time.monotonic() + 15
                    await asyncio.gather(group_slot(owner, plan, phase, True, record_for("owner"), deadline),
                                         group_slot(member, plan, phase, False, record_for("member"), deadline))
                with closing(sqlite3.connect(db)) as conn:
                    messages, issues = reconcile_group(conn, plan, evidence)
                assert len(messages) == 2 and not issues, (evidence, issues)
                print("PASS Qt group mute/unmute, member controls and clear floor, owner retained history")
            finally:
                await owner.stop()
                await member.stop()


if __name__ == "__main__":
    asyncio.run(run(sys.argv[1]))
