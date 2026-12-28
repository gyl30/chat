from contextlib import redirect_stdout
from hashlib import sha256
from io import StringIO
import json
from pathlib import Path
import sqlite3
import sys
import tempfile
from types import SimpleNamespace

from soak_models import ModelAudit
from soak_workers import compare

PEOPLE = [{"actor": actor, "user": actor + 1, "group": 10, "direct": 20} for actor in (0, 1)]
BODY = "稳定窗口内的消息"
CHECKSUM = sha256(BODY.encode()).hexdigest()


def database(root):
    conn = sqlite3.connect(root / "snapshot.sqlite3")
    conn.row_factory = sqlite3.Row
    conn.executescript("""
        CREATE TABLE messages(id,client_id,sender_id,conversation_id,body,archive_key,markdown,reply_to_id,
                              deleted,edited_at,created_at,content,original_sender);
        CREATE TABLE message_attachments(message_id,object_key);
        CREATE TABLE files(object_key,filename,size,media_type,checksum);
        CREATE TABLE message_bookmarks(user_id,message_id);
        CREATE TABLE conversation_members(user_id,conversation_id,visible_after);
        INSERT INTO conversation_members VALUES(1,10,0),(2,10,0),(1,20,0),(2,20,0);
    """)
    conn.execute("INSERT INTO messages VALUES(1,100,1,10,?,NULL,0,NULL,0,NULL,20000,'message',NULL)", (BODY,))
    return conn


def message(actor, **overrides):
    return dict(id=1, conversation=10, sha256=CHECKSUM, client_id=100 if actor == 0 else 0, sender=1, deleted=False,
                edited_at=0, markdown=False, reply=0, forwarded_user=0, content="message") | overrides


def frame(actor, time, rows, *, room=10, visit=1, connection=1, history=1, floor=0, tail=True, connected=True, ready=True):
    ids = [row["id"] for row in rows]
    return dict(user=actor + 1, conversation=room, first=min(ids, default=0), last=max(ids, default=0),
                visit=visit, connection=connection, history=history, floor=floor, tail=tail,
                ready=ready, connected=connected, pid=actor + 400, observed_utc=time)


def availability(kind, actor):
    for second in range(10, 200, 10):
        options = {}
        if actor == 1 and 30 <= second <= 110:
            if kind == "long-not-ready":
                options = dict(ready=False, visit=second)
            if kind in ("long-disconnect", "reconnect", "late-recovery"):
                options = dict(connected=False)
            if kind == "no-conversation":
                options = dict(room=0, ready=False)
        if actor == 1 and kind == "late-recovery" and second <= 150 and second > 110:
            options = dict(connected=False)
        yield dict(event="model_health", monotonic=second, model=frame(actor, second, [], **options))


def observations(kind, actor):
    row = message(actor)
    first, final = [row], [row]
    initial = dict()
    settled = dict()
    if actor == 1:
        if kind == "wrong-room":
            initial.update(room=20)
            settled.update(room=20)
        if kind == "lost-final":
            final = []
        if kind in ("late-only", "pagination", "reconnect"):
            first = []
        if kind == "foreign-row":
            first.append(message(actor, id=2, conversation=999))
        if kind == "duplicate":
            first += [row]
        if kind == "pagination":
            initial.update(tail=False)
            settled.update(history=2)
        if kind == "switch":
            settled.update(room=20, visit=2)
            final = []
        if kind == "clear":
            settled.update(floor=1)
            final = []
        if kind == "reconnect":
            settled.update(connection=2, history=2)
    state = frame(actor, 100, first, **initial)
    anchor = dict(state, observed_utc=10)
    return [
        dict(event="model", operation=f"8-{actor}-0", anchor=anchor, mode="live" if state["tail"] else "history",
             reset=True, removed=[], rows=first, model=state),
        dict(event="final_model", model=dict(frame(actor, 200, final, **settled), rows=final)),
        dict(event="final_journal", outbox=[], drafts=[], tasks=[], installation=f"installation-{actor}"),
    ]


def records(root, kind):
    for actor in (0, 1):
        folder = root / str(actor)
        folder.mkdir()
        planned = [] if actor else [dict(event="intent", operation="8-0-0", conversation=10, kind="text",
                                         expected=dict(sha256=CHECKSUM, reply=0, markdown=False))]
        entries = planned + list(availability(kind, actor)) + observations(kind, actor)
        with (folder / "events.jsonl").open("w") as log:
            for entry in entries:
                print(json.dumps(dict(entry, actor=actor, user=actor + 1, host="b-B" if actor == 1 else "a-A")), file=log)


def verify(compare_fn, root, kind, issue):
    root.mkdir()
    with database(root) as conn:
        if kind == "clear":
            conn.execute("UPDATE conversation_members SET visible_after=1 WHERE user_id=2 AND conversation_id=10")
        if kind in ("reconnect", "late-recovery"):
            (root / "network-observed.json").write_text(json.dumps([
                dict(utc=30, actual_delay=0, actual_duration=40, node="b", lane="1")
            ]))
        roster = root / "roster.json"
        roster.write_text(json.dumps(PEOPLE))
        records(root, kind)
        args = SimpleNamespace(roster=roster, logs=root, cycles=None, bundle_seed=None, bundle_gc_audit=None, signals=False,
                               transfer_seed=None, mutation_seed=None, group_seed=None, unread_seed=None, rejoin_seed=None,
                               profile_seed=None)
        with redirect_stdout(StringIO()) as output:
            result = compare_fn(args, conn, lambda row: row["body"])
    findings = json.loads(output.getvalue())["issues"]
    if issue:
        assert result and any(issue in finding for finding in findings), (kind, findings)
    else:
        assert not result and not findings, (kind, findings)
    print("PASS", kind, flush=True)


def withdrawal(root):
    with database(root) as conn:
        conn.execute("UPDATE messages SET deleted=1,body='' WHERE id=1")
        audit = ModelAudit(conn, lambda row: row["body"], {p["actor"]: p for p in PEOPLE}, [])
        live = message(1)
        audit.check(1, "b-A", "model", frame(1, 100, [live]), {1: live}, "live", None, None)
        tombstone = message(1, deleted=True, sha256=sha256(b"").hexdigest())
        audit.check(1, "b-A", "final_model", frame(1, 200, [tombstone]), {1: tombstone}, "settled", None, None)
        assert not audit.issues, audit.issues
    print("PASS withdrawal", flush=True)


def complete_health(root):
    root.mkdir()
    with database(root) as conn:
        audit = ModelAudit(conn, lambda row: row["body"], {p["actor"]: p for p in PEOPLE}, [], require_health=True)
        states = [(second, second, frame(0, second, [], room=0, ready=False), "a-A")
                  for second in range(10, 121, 10)]
        audit.check_health(0, states, 10, 120)
        assert not audit.issues, audit.issues
        audit.check_health(0, states[:2] + states[-2:], 10, 120)
        assert audit.issues == [[0, "model_health_evidence_incomplete"]]
    print("PASS idle client without a room stays healthy; missing samples remain inconclusive", flush=True)


def recovery_deadline(root):
    root.mkdir()
    planned = [dict(utc=100, actual_delay=0, actual_duration=20, node="b", lane="1")]
    disconnected = "unexpected_disconnect_timeout"
    incomplete = "model_health_evidence_incomplete"
    with database(root) as conn:
        for name, start, last_down, recovery, faults, gap, issue in (
            ("before-deadline", 100, 145, 155, [], (), None),
            ("healthy-at-deadline", 100, 150, 160, [], (), None),
            ("down-at-deadline", 100, 160, None, [], (), disconnected),
            ("recovery-after-deadline-sample", 100, 160, 170, [], (), disconnected),
            ("down-past-deadline", 100, 170, 180, [], (160,), disconnected),
            ("planned-recovery", 105, 175, 185, planned, (), None),
            ("planned-timeout", 105, 185, 195, planned, (), "planned_recovery_timeout"),
            ("later-outage-before-deadline", 105, 195, 200,
             planned + [dict(utc=174, actual_delay=0, actual_duration=15, mode="offline", node="b", lane="1")], (), None),
            ("later-outage-does-not-reset-remaining-budget", 105, 205, 215,
             planned + [dict(utc=174, actual_delay=0, actual_duration=15, mode="offline", node="b", lane="1")], (),
             "planned_recovery_timeout"),
            ("outage-at-deadline-does-not-erase-timeout", 105, 195, 205,
             planned + [dict(utc=185, actual_delay=0, actual_duration=15, mode="offline", node="b", lane="1")], (),
             "planned_recovery_timeout"),
            ("recovery-between-samples", 100, 150, 170, [], (160,), incomplete),
            ("long-gap", 100, 170, 180, [], tuple(range(110, 170, 10)), incomplete),
        ):
            audit = ModelAudit(conn, lambda row: row["body"], {}, faults, require_health=True)
            ticks = [t for t in range(start, (recovery or last_down) + 1, 10) if t not in gap]
            if recovery is not None and ticks[-1] != recovery:
                ticks.append(recovery)
            states = [(t, t, frame(0, t, [], connected=t > last_down), "b-B") for t in ticks]
            audit.check_health(0, states, start, ticks[-1])
            assert [entry[1] for entry in audit.issues] == ([issue] if issue else []), (name, audit.issues)
        audit = ModelAudit(conn, lambda row: row["body"], {}, [], require_health=True)
        audit.check_health(0, [], 100, 180)
        assert audit.issues == [[0, incomplete]]
        audit = ModelAudit(conn, lambda row: row["body"], {}, planned, require_health=True)
        audit.check_health(0, [(t, t, frame(0, t, [], ready=t != 180), "b-B")
                               for t in (130, 150, 170, 180, 190)], 130, 190)
        assert audit.issues == [], audit.issues
    print("PASS recovery deadline, planned faults and inconclusive sampling", flush=True)


def fault_window_rows(root):
    root.mkdir()
    with database(root) as conn:
        faults = [dict(utc=100, actual_delay=0, actual_duration=20, node="b", lane="1")]
        for actor, client_id, valid in ((0, 0, True), (0, 100, True), (0, 101, False), (1, 100, False)):
            audit = ModelAudit(conn, lambda row: row["body"], {p["actor"]: p for p in PEOPLE}, faults)
            row = message(actor, client_id=client_id)
            audit.check(actor, "b-B", "model", frame(actor, 150, [row]), {1: row}, "live", None, None)
            assert bool(audit.issues) != valid, audit.issues
            assert ((actor, 1) in audit.coverage) == valid, audit.coverage
        audit = ModelAudit(conn, lambda row: row["body"], {p["actor"]: p for p in PEOPLE}, faults)
        row = message(0, client_id=0, sha256="incorrect")
        audit.check(0, "b-B", "model", frame(0, 150, [row]), {1: row}, "live", None, None)
        assert [issue[1] for issue in audit.issues] == ["model_payload"]
        assert not audit.coverage
    print("PASS planned recovery counts verified rows and preserves message identity and payload checks", flush=True)


def revisit_snapshot_boundary(root):
    root.mkdir()
    with database(root) as conn:
        conn.execute("UPDATE messages SET conversation_id=20 WHERE id=1")
        log = root / "events.jsonl"
        for intent_at, observed_at, response_monotonic, operation, issues in (
            (19, 30, 2, "return", []),
            (19, 18.8, 2, "return", []),
            (26, 30, 2, "return", ["missing_model_message"]),
            (19, 30, 0, "return", ["unpaired_revisit"]),
            (19, 30, 2, "different", ["unpaired_revisit"]),
        ):
            intent = dict(event="revisit_intent", operation=operation, conversation=20, utc=intent_at, monotonic=1)
            revisit = dict(event="revisit_model", operation="return", at_latest=True,
                           monotonic=response_monotonic, model=dict(frame(0, observed_at, [], room=20), rows=[]))
            settled = dict(event="final_model", model=dict(
                frame(0, 31, [message(0, conversation=20)], room=20), rows=[message(0, conversation=20)]))
            log.write_text("".join(json.dumps(dict(event, actor=0, host="b-A")) + "\n"
                                   for event in (intent, revisit, settled)))
            audit = ModelAudit(conn, lambda row: row["body"], {p["actor"]: p for p in PEOPLE}, [])
            audit.read(log)
            assert [issue[1] for issue in audit.issues] == issues, audit.issues
            if not issues:
                assert (0, 1) in audit.coverage
    print("PASS history snapshot respects the paired request start and still detects older missing rows", flush=True)


def main():
    negative = {"wrong-room": "wrong_model_conversation_or_waterline", "lost-final": "missing_model_message",
                "late-only": "missing_model_message", "foreign-row": "unexpected_model_message"}
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        if len(sys.argv) > 1:
            source = Path(sys.argv[1])
            baseline = {"__file__": str(source), "__name__": "baseline_soak_workers"}
            exec(compile(source.read_bytes(), str(source), "exec"), baseline)
            for scenario in negative:
                verify(baseline["compare"], root / scenario, scenario, None)
            return
        for scenario, issue in (negative | {"duplicate": "duplicate_model_message",
                                             "pagination": None, "switch": None, "clear": None, "reconnect": None,
                                             "no-conversation": None, "long-not-ready": "model_not_ready_timeout",
                                             "long-disconnect": "unexpected_disconnect_timeout",
                                             "late-recovery": "planned_recovery_timeout"}).items():
            verify(compare, root / scenario, scenario, issue)
        withdrawal(root)
        complete_health(root / "health")
        recovery_deadline(root / "deadline")
        fault_window_rows(root / "fault-rows")
        revisit_snapshot_boundary(root / "revisit")


if __name__ == "__main__":
    main()
