"""Reconstruct and verify time-scoped Qt observations against a server snapshot."""

from bisect import bisect_left, bisect_right
from collections import defaultdict
from hashlib import sha256
import json

# Controller and Guests must agree within two seconds at qualification.
# Allow five seconds across two clocks and the probe round trip.
CLOCK_MARGIN = 5
# After shaping is restored, allow one heartbeat detection/reconnect window.
RECOVERY_MARGIN = 60
FRAMES = {"model", "before_planned_read", "revisit_model", "end_of_load", "final_model"}
ROOM_FIELDS = ("direct", "group", "lifecycle_group", "unread_group", "rejoin_group")


def model_scope(state):
    return tuple(state[field] for field in ("pid", "user", "conversation", "visit", "connection", "history", "floor"))


def ready(state):
    return state["connected"] and state["ready"]


def observation_mode(anchor, state):
    before, after = model_scope(anchor), model_scope(state)
    if before[0] != after[0] or before[4] != after[4]:
        return "reconnect"
    if before[1:4] != after[1:4] or before[6] != after[6]:
        return "history"
    if before[5] != after[5]:
        return "refresh"
    return "live" if ready(anchor) and anchor["tail"] else "history"


class ModelAudit:
    def __init__(self, conn, body, people, faults):
        self.people = people
        self.rows = {}
        self.rooms = defaultdict(list)
        self.members = {(row[0], row[1]): row[2] for row in conn.execute(
            "SELECT user_id,conversation_id,visible_after FROM conversation_members"
        )}
        for row in conn.execute("""
            SELECT m.*, f.filename, f.size AS file_size, f.media_type, f.checksum AS file_checksum
            FROM messages m
            LEFT JOIN message_attachments a ON a.message_id=m.id
            LEFT JOIN files f ON f.object_key=a.object_key
            ORDER BY m.id
        """):
            self.rows[row["id"]] = (row, sha256(body(row).encode()).hexdigest())
            self.rooms[row["conversation_id"]].append(row["id"])
        self.faults = defaultdict(list)
        for fault in faults:
            started = fault["utc"] + fault["actual_delay"]
            host = fault["node"] + "-" + {"1": "B", "2": "C", "3": "D"}[fault["lane"]]
            self.faults[host].append((started - CLOCK_MARGIN, started + fault["actual_duration"] + RECOVERY_MARGIN))
        self.issues = []
        self.coverage = set()
        self.seen_actors = set()
        self.final_actors = set()
        self.incomplete = set()
        self.modes = defaultdict(int)

    def read(self, path):
        actor = None
        scope = None
        cycle_rows = {}
        previous = None
        last_time = 0
        with path.open() as stream:
            for entry in map(json.loads, stream):
                event = entry["event"]
                if event not in FRAMES:
                    continue
                current_actor = entry["actor"]
                if actor is None:
                    actor = current_actor
                    if actor in self.seen_actors or actor not in self.people:
                        self.issues.append([actor, "duplicate_or_unknown_observer"])
                        return
                    self.seen_actors.add(actor)
                if current_actor != actor:
                    self.issues.append([actor, "mixed_observers"])
                    return
                state = entry["model"]
                if not {"visit", "history", "connection", "pid", "ready", "connected", "tail", "observed_utc"} <= state.keys():
                    self.issues.append([actor, "model_evidence_insufficient"])
                    self.incomplete.add(actor)
                    return
                observed = state["observed_utc"]
                if observed < last_time - CLOCK_MARGIN:
                    self.issues.append([actor, "model_clock_changed", observed])
                last_time = observed
                if actor in self.final_actors:
                    self.issues.append([actor, "observation_after_final_model", event])
                    return
                if event == "final_model":
                    self.final_actors.add(actor)
                current_scope = model_scope(state)
                if event == "model" and not {"reset", "removed", "anchor", "mode", "operation"} <= entry.keys():
                    self.issues.append([actor, "model_delta_evidence_insufficient"])
                    self.incomplete.add(actor)
                    return
                updates = entry["rows"] if event == "model" else state["rows"]
                rows = {row["id"]: row for row in updates if row["id"]}
                if len(rows) != sum(bool(row["id"]) for row in updates):
                    self.issues.append([actor, "duplicate_model_message", event, observed])
                anchor = previous
                mode = {"revisit_model": "refresh", "before_planned_read": "history"}.get(event, "settled")
                if event == "model":
                    if entry["reset"] != (scope != current_scope) or (
                        set(entry["removed"]) & rows.keys() or not set(entry["removed"]) <= cycle_rows.keys()
                        or (entry["reset"] and entry["removed"])
                    ):
                        self.issues.append([actor, "invalid_model_delta", entry["operation"]])
                        return
                    if entry["reset"]:
                        cycle_rows.clear()
                    for removed in entry["removed"]:
                        del cycle_rows[removed]
                    cycle_rows.update(rows)
                    scope, rows = current_scope, cycle_rows
                    anchor = entry["anchor"]
                    mode = observation_mode(anchor, state)
                    if mode != entry["mode"] or anchor["observed_utc"] > observed:
                        self.issues.append([actor, "invalid_model_window", entry["operation"]])
                if event == "revisit_model" and (not entry["at_latest"] or state["conversation"] != self.people[actor]["direct"]):
                    self.issues.append([actor, "revisit_not_at_requested_tail", observed])
                self.check(actor, entry["host"], event, state, rows, mode, anchor, previous)
                previous = state

    def check(self, actor, host, event, state, rows, mode, anchor, previous):
        person = self.people[actor]
        user, conversation, floor = (state[key] for key in ("user", "conversation", "floor"))
        when = state["observed_utc"]
        past = (when - CLOCK_MARGIN) * 1000
        final = event == "final_model"
        bounds = (state["first"], state["last"])
        if user != person["user"] or (conversation and conversation not in {person.get(key) for key in ROOM_FIELDS}):
            self.issues.append([actor, "unexpected_model_scope", event, user, conversation])
            return
        if final and (not state["connected"] or (conversation and not state["ready"])):
            self.issues.append([actor, "final_model_not_ready", conversation, when])
        if bounds != (min(rows, default=0), max(rows, default=0)):
            self.issues.append([actor, "model_bounds", conversation, when, list(bounds)])
        if not conversation:
            if rows or floor:
                self.issues.append([actor, "rows_without_conversation", when])
            return
        if final and self.members.get((user, conversation)) != floor:
            self.issues.append([actor, "final_model_permission", conversation, floor])
            return

        window_start = anchor["observed_utc"] if anchor and mode == "live" else when
        online = ready(state) and not any(window_start <= end and when >= start for start, end in self.faults[host])
        if online:
            self.modes[mode] += 1
        # Validate the rows even during a fault. Missing rows only prove a sync issue in a stable window.
        for ident, actual in rows.items():
            if ident not in self.rows:
                self.issues.append([actor, "unexpected_model_message", conversation, ident, when])
                continue
            expected, digest = self.rows[ident]
            if actual.get("conversation") != conversation or expected["conversation_id"] != conversation or ident <= floor:
                self.issues.append([actor, "wrong_model_conversation_or_waterline", conversation, ident, when])
                continue
            structural = (expected["sender_id"], (expected["client_id"] or 0) if user == expected["sender_id"] else 0, expected["content"])
            if tuple(actual.get(key) for key in ("sender", "client_id", "content")) != structural:
                self.issues.append([actor, "model_identity_or_structure", conversation, ident, when])
                continue
            expected_version = expected["edited_at"] or 0
            version = actual["edited_at"]
            deleted = bool(actual["deleted"])
            if (version > expected_version or (deleted and not expected["deleted"]) or
                    (online and expected_version <= past and version != expected_version) or
                    (final and online and deleted != bool(expected["deleted"]))):
                self.issues.append([actor, "model_version", conversation, ident, when])
                continue
            # Deletion has no server timestamp. The dedicated mutation observations
            # establish its order; only compare an earlier row to its matching version.
            same_payload = deleted == bool(expected["deleted"]) and version == expected_version
            reply = expected["reply_to_id"] or 0
            if same_payload:
                attachment = None if expected["filename"] is None else {
                    "name": expected["filename"], "size": expected["file_size"], "type": expected["media_type"],
                }
                if (actual["sha256"] != digest or bool(actual["markdown"]) != bool(expected["markdown"])
                        or actual["reply"] != (reply if reply > floor else 0)
                        or actual.get("attachment") != attachment
                        or actual["forwarded_user"] != ((expected["original_sender"] or 0) if not deleted else 0)):
                    self.issues.append([actor, "model_payload", conversation, ident, when])
                    continue
            if online:
                self.coverage.add((actor, ident))

        if not online:
            return
        first, last = bounds
        if previous and ready(previous) and model_scope(previous) == model_scope(state):
            # No reload or permission change can explain dropping an already loaded edge.
            firsts = [value for value in (first, previous["first"]) if value]
            first, last = min(firsts, default=0), max(last, previous["last"])
        ids = self.rooms[conversation]
        start = bisect_left(ids, max(floor + 1, first))
        end = len(ids) if state["tail"] else bisect_right(ids, last)
        for ident in ids[start:end]:
            expected, _ = self.rows[ident]
            if ident not in rows and expected["created_at"] <= past:
                self.issues.append([actor, "missing_model_message", mode, conversation, ident, when])
