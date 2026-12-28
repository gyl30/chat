from bisect import bisect_left, bisect_right
from collections import defaultdict
from hashlib import sha256
import json

CLOCK_MARGIN = 5
RECOVERY_MARGIN = 60
HEALTH_INTERVAL = 10
HEALTH_MAX_GAP = 40
FRAMES = {"model", "before_planned_read", "before_forward", "forward_source_read", "revisit_model", "end_of_load", "final_model"}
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
    def __init__(self, conn, body, people, faults, *, require_health=False):
        self.people = people
        self.require_health = require_health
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
        self.interruptions = defaultdict(list)
        for fault in faults:
            started = fault["utc"] + fault["actual_delay"]
            host = fault["node"] + "-" + {"1": "B", "2": "C", "3": "D"}[fault["lane"]]
            ended = started + fault["actual_duration"]
            self.faults[host].append((started - CLOCK_MARGIN, ended + RECOVERY_MARGIN))
            if fault.get("mode") in ("offline", "down-only"):
                self.interruptions[host].append((started, ended))
        for spans in self.interruptions.values():
            spans.sort()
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
        revisit = None
        last_time = 0
        health = []
        started = finished = None
        with path.open() as stream:
            for entry in map(json.loads, stream):
                event = entry["event"]
                if event == "ready":
                    started = entry["load_start_monotonic"]
                if event == "final_model":
                    finished = entry.get("monotonic")
                if event not in FRAMES and event not in {"model_health", "revisit_intent"}:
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
                if event == "revisit_intent":
                    if revisit is not None or actor in self.final_actors:
                        self.issues.append([actor, "unpaired_revisit", entry["operation"]])
                        return
                    revisit = entry
                    continue
                state = entry["model"]
                if not {"visit", "history", "connection", "pid", "ready", "connected", "tail", "observed_utc"} <= state.keys():
                    self.issues.append([actor, "model_evidence_insufficient"])
                    self.incomplete.add(actor)
                    return
                observed = state["observed_utc"]
                if actor in self.final_actors:
                    self.issues.append([actor, "observation_after_final_model", event])
                    return
                if event == "model_health":
                    health.append((entry["monotonic"], observed, state, entry["host"]))
                    continue
                if observed < last_time - CLOCK_MARGIN:
                    self.issues.append([actor, "model_clock_changed", observed])
                last_time = observed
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
                if event == "before_forward":
                    anchor = entry["anchor"]
                    mode = observation_mode(anchor, state)
                    if anchor["observed_utc"] > observed:
                        self.issues.append([actor, "invalid_model_window", entry["operation"]])
                if event == "forward_source_read":
                    mode = "history"
                planned_recovery = any(begin <= observed <= end for begin, end in self.faults[entry["host"]])
                requested_at = None
                if event == "forward_source_read" and (
                        state["conversation"] != self.people[actor]["group"] or not entry["at_latest"]) and not planned_recovery:
                    self.issues.append([actor, "forward_source_read_not_at_tail", entry["operation"]])
                if event == "revisit_model":
                    direct = self.people[actor]["direct"]
                    if (revisit is None or revisit["operation"] != entry["operation"] or revisit["host"] != entry["host"]
                            or revisit["conversation"] != direct or revisit["monotonic"] >= entry["monotonic"]):
                        self.issues.append([actor, "unpaired_revisit", entry["operation"]])
                        return
                    requested_at = revisit["utc"]
                    revisit = None
                    if (state["conversation"] != direct or not entry["at_latest"]) and not planned_recovery:
                        self.issues.append([actor, "revisit_not_at_requested_tail", observed])
                self.check(actor, entry["host"], event, state, rows, mode, anchor, previous, requested_at=requested_at)
                previous = state
        if revisit is not None:
            self.issues.append([actor, "unpaired_revisit", revisit["operation"]])
        if actor is not None:
            self.check_health(actor, health, started, finished)

    def check_health(self, actor, observations, started, finished):
        last = None
        outage = None
        reported = False
        gap = False
        last_healthy = None
        for monotonic, utc, state, host in observations:
            if last is not None:
                if monotonic <= last[0] or abs((utc - last[1]) - (monotonic - last[0])) > CLOCK_MARGIN:
                    self.issues.append([actor, "health_clock_changed", utc])
                    return
                if monotonic - last[0] > HEALTH_MAX_GAP:
                    gap = True
                    outage = None
            last = monotonic, utc
            problem = ("unexpected_disconnect_timeout" if not state["connected"]
                       else "model_not_ready_timeout" if state["conversation"] and not state["ready"] else None)
            if problem is None:
                gap |= outage is not None and not reported and monotonic > outage[0]
                outage = None
                reported = False
                last_healthy = utc
                continue
            if outage is None:
                planned = max((end for begin, end in self.faults[host]
                               if begin <= utc <= end + CLOCK_MARGIN
                               and (last_healthy is None or last_healthy < end - RECOVERY_MARGIN + CLOCK_MARGIN)),
                              default=0)
                allowance = RECOVERY_MARGIN
                if planned:
                    deadline = planned + CLOCK_MARGIN
                    reachable_since = planned - RECOVERY_MARGIN
                    for begin, end in self.interruptions[host]:
                        if begin >= deadline:
                            break
                        if end > reachable_since:
                            deadline += end - max(begin, reachable_since)
                            reachable_since = end
                    allowance = deadline - utc
                outage = monotonic + allowance, utc, "planned_recovery_timeout" if planned else problem
                reported = False
            deadline, since, reason = outage
            if monotonic >= deadline and not reported:
                self.issues.append([actor, reason, since, utc, state["conversation"], state["visit"], state["connection"]])
                reported = True
        if self.require_health and (
            not observations or started is None or finished is None or gap
            or observations[0][0] > started + HEALTH_MAX_GAP
            or finished - observations[-1][0] > HEALTH_MAX_GAP
        ):
            self.issues.append([actor, "model_health_evidence_incomplete"])
            self.incomplete.add(actor)

    def check(self, actor, host, event, state, rows, mode, anchor, previous, *, requested_at=None):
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
        for ident, actual in rows.items():
            if ident not in self.rows:
                self.issues.append([actor, "unexpected_model_message", conversation, ident, when])
                continue
            expected, digest = self.rows[ident]
            if actual.get("conversation") != conversation or expected["conversation_id"] != conversation or ident <= floor:
                self.issues.append([actor, "wrong_model_conversation_or_waterline", conversation, ident, when])
                continue
            client_ids = (0, expected["client_id"] or 0) if user == expected["sender_id"] else (0,)
            if (actual.get("sender") != expected["sender_id"] or actual.get("content") != expected["content"]
                    or actual.get("client_id") not in client_ids):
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
            if online or (ready(state) and same_payload):
                self.coverage.add((actor, ident))

        if not online:
            return
        first, last = bounds
        if previous and ready(previous) and model_scope(previous) == model_scope(state):
            firsts = [value for value in (first, previous["first"]) if value]
            first, last = min(firsts, default=0), max(last, previous["last"])
        ids = self.rooms[conversation]
        start = bisect_left(ids, max(floor + 1, first))
        end = len(ids) if state["tail"] else bisect_right(ids, last)
        visible_before = past if requested_at is None else (requested_at - CLOCK_MARGIN) * 1000
        for ident in ids[start:end]:
            expected, _ = self.rows[ident]
            if ident not in rows and expected["created_at"] <= visible_before:
                self.issues.append([actor, "missing_model_message", mode, conversation, ident, when])
