import argparse
from collections import defaultdict
import json
import math
from pathlib import Path


def percentile(values, q):
    return values[math.ceil(q * len(values)) - 1] if values else None


def distribution(durations):
    durations = sorted(durations)
    result = {name: percentile(durations, q) for name, q in (("p50", .50), ("p95", .95), ("p99", .99), ("max", 1.0))}
    return {key: round(value, 6) if value is not None else None for key, value in result.items()}


def fault_overlap(intent, terminal, faults):
    guest, lane = intent["host"].split("-", 1)
    if lane == "A":
        return []
    matches = []
    for event in faults:
        if event["node"] != guest or {"B": "1", "C": "2", "D": "3"}.get(lane) != str(event["lane"]):
            continue
        start = event["utc"] + event["actual_delay"]
        end = start + event["actual_duration"]
        if start <= terminal["utc"] and intent["utc"] <= end:
            matches.append(event["id"])
    return matches


def summarize(stage):
    report = json.loads((stage / "report.json").read_text())
    if report["state"] != "PASSED":
        raise ValueError("performance report requires a formally passed stage")
    duration = report["actual_min_actor_seconds"]
    faults = report["network"]
    groups = defaultdict(list)
    download_seconds = defaultdict(list)
    totals = defaultdict(int)
    late = []
    fault_event_intents = defaultdict(int)
    trace = {}
    for path in sorted(stage.glob("node-*/clients/actor*/events.jsonl")):
        records = defaultdict(dict)
        for line in path.open():
            row = json.loads(line)
            event = row["event"]
            key = row.get("operation")
            if key and event in {"intent", "settled", "pending", "download"}:
                if event in records[key]:
                    raise ValueError(f"duplicate {event} for {key}")
                records[key][event] = row
            elif event in {"transfer_upload_paused", "transfer_upload_continued", "transfer_upload_published",
                           "transfer_download_retry_intent", "transfer_download_retried"}:
                if event in trace:
                    raise ValueError(f"duplicate {event}")
                trace[event] = row["monotonic"]
        for key, operation in records.items():
            base = operation["intent"]
            settled, pending = (operation.get(name) for name in ("settled", "pending"))
            if bool(settled) == bool(pending):
                raise ValueError(f"unexpected observation count for {key}")
            group = base["host"], base["kind"]
            totals[group] += 1
            window = fault_overlap(base, settled or pending, faults)
            for fault in window:
                fault_event_intents[fault] += 1
            if not settled:
                late.append({"operation": key, "host": group[0], "kind": group[1], "overlap": window})
                continue
            elapsed = settled["monotonic"] - base["monotonic"]
            if elapsed < 0:
                raise ValueError(f"invalid clock sequence for {key}")
            groups[group, bool(window)].append(elapsed)
            if (download := operation.get("download")) and download.get("sha256"):
                download_seconds[group[0]].append(download["monotonic"] - settled["monotonic"])
    count = sum(totals.values())
    if count != report["reconciliation"]["intents"]:
        raise ValueError("observation ledger disagrees with the recorded stage intent count")
    lane_rows = []
    for (host, kind), n in sorted(totals.items()):
        normal, overlapping = (groups[(host, kind), fault] for fault in (False, True))
        lane_rows.append({"host": host, "kind": kind, "intents": n, "observed_in_slot": len(normal) + len(overlapping),
                          "all_seconds": distribution(normal + overlapping),
                          "not_overlapping": {"samples": len(normal), "seconds": distribution(normal)},
                          "overlapping_fault": {"samples": len(overlapping), "seconds": distribution(overlapping)}})
    phases = {}
    for name, beginning, end in (
        ("upload_continue_to_publication", "transfer_upload_continued", "transfer_upload_published"),
        ("download_retry_to_observation", "transfer_download_retry_intent", "transfer_download_retried"),
    ):
        if beginning in trace and end in trace:
            phases[name] = round(trace[end] - trace[beginning], 6)
    return {"scope": "monotonic intent-to-sender Qt model observation; includes UI, local scheduling and polling",
            "fault_cohort": "same lane: overlap with actual application-to-restoration interval; no post-fault padding",
            "download_scope": "same-client sorted observations from attachment publication observation to saved-file confirmation",
            "duration_seconds": duration, "base_intents": count, "base_intents_per_second": round(count / duration, 6),
            "committed_base_writes": report["reconciliation"]["committed"], "fault_event_intents": fault_event_intents,
            "lanes": lane_rows, "not_observed_in_slot": late,
            "same_client_download_seconds": {lane: {"samples": len(values), **distribution(values)} for lane, values in sorted(download_seconds.items())},
            "bounded_transfer_phase_seconds": phases}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(
        description="Derive read-only performance measurements from a terminal soak stage.\n\n"
        "These are observation latencies, not wire RTT or server handling time. "
        "Never sample missing results as zero, or pool planned fault data into steady state."
    )
    parser.add_argument("stage", type=Path)
    print(json.dumps(summarize(parser.parse_args().stage), indent=2))
