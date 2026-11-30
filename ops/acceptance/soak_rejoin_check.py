"""Exercise the same leave/rejoin workload in a dual-Qt disposable fixture."""
import asyncio
from contextlib import closing
from pathlib import Path
import sqlite3
import sys
import tempfile
import time

from desktop import Desktop
from fixture import fixture
from soak_group_lifecycle import GROUP_ROLES
from soak_rejoin import REJOIN_TITLE, reconcile_rejoin, rejoin_plan, rejoin_slot


async def run(probe):
    async with fixture() as (db, _login, a, _b, direct, _pid):
        room = (await a.ok("create_group", title=REJOIN_TITLE, members=[2]))["conversation"]
        invite = (await a.ok("create_group_invite", conversation=room))["token"]
        url = f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws"
        plan = rejoin_plan([{"actor": GROUP_ROLES[role], "user": user, "rejoin_group": room}
                           for role, user in (("owner", 1), ("member", 2))], 123)
        evidence = {}

        def record_for(role):
            def record(event, **fields):
                assert event not in evidence
                evidence[event] = dict(actor=GROUP_ROLES[role], **fields)
                print(event, flush=True)
            return record

        with tempfile.TemporaryDirectory(prefix="chat-soak-rejoin-") as folder:
            root = Path(folder)
            owner, member = Desktop(), Desktop()
            try:
                for ui, name, user in ((owner, "a", 1), (member, "b", 2)):
                    await ui.start(probe, root / name, url, name, user, "pass", platform="offscreen")
                    await ui.wait("select", lambda r: r["ok"], conv=direct)
                for phase in ("leave", "join"):
                    deadline = time.monotonic() + 15
                    await asyncio.gather(rejoin_slot(owner, plan, phase, True, None, record_for("owner"), deadline),
                                         rejoin_slot(member, plan, phase, False, invite, record_for("member"), deadline))
                with closing(sqlite3.connect(db)) as conn:
                    ids, issues = reconcile_rejoin(conn, plan, evidence)
                assert len(ids) == 3 and not issues, (evidence, issues)
                print("PASS Qt leave/rejoin, absent-period history excluded, owner and SQLite scope reconcile")
            finally:
                await owner.stop()
                await member.stop()


if __name__ == "__main__":
    asyncio.run(run(sys.argv[1]))
