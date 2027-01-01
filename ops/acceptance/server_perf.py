import argparse
import asyncio
from contextlib import closing
from itertools import count
import json
from pathlib import Path
import sqlite3
import statistics
import time

from fixture import database, fixture
from search_bench import pipeline, quantiles, seed


CASES = (
    "sync", "history_page", "history_before", "history_after", "history_around",
    "search_popular", "search_rare",
    "search_nohit", "search_deep", "search_combined", "send_message", "pipeline_writes",
    "parallel_writes", "parallel_searches", "reads_during_writes", "search_send_overlap",
)


def check_sqlite():
    try:
        with closing(sqlite3.connect(":memory:")) as conn:
            conn.execute("CREATE VIRTUAL TABLE probe USING fts5(tokens,content='',contentless_delete=1)")
            conn.execute("SELECT concat_ws(' ', 'a', 'b')")
    except sqlite3.Error as error:
        raise SystemExit(
            f"Python SQLite {sqlite3.sqlite_version} 不支持造数所需的 FTS5 或 concat_ws，"
            f"请加载仓库 SQLite 运行库。{error}"
        ) from error


def seed_direct(db, direct, rows):
    with closing(database(db)) as conn, conn:
        conn.executemany(
            "INSERT INTO messages(conversation_id,sender_id,body,created_at) VALUES(?,?,?,?)",
            ((direct, 1 if i % 2 else 2, f"direct message {i} 历史消息", 1000 + i) for i in range(rows)),
        )
        ids = [row[0] for row in conn.execute(
            "SELECT id FROM messages WHERE conversation_id=? ORDER BY id", (direct,)
        )]
    return ids


def summary(values):
    p95, p99 = quantiles(values)
    return dict(n=len(values), median=statistics.median(values), mean=statistics.fmean(values),
                p95=p95, p99=p99, min=min(values), max=max(values))


def check_result(name, result, ids, rows):
    if name == "sync":
        if result["more"] or len(result["conversations"]) != 121:
            raise ValueError("同步未完整返回 120 个群和 1 个私聊")
        unread = sum(entry["unread"] for entry in result["conversations"])
        if unread != min(999, (len(ids) + 1) // 2):
            raise ValueError(f"同步未读数错误，实际 {unread}")
    elif name.startswith("history_"):
        mid = len(ids) // 2
        expected, more, newer = {
            "history_page": (ids[-50:], True, False),
            "history_before": (ids[mid - 50:mid], mid > 50, False),
            "history_after": (ids[mid:mid + 50], len(ids) > mid + 50, len(ids) > mid + 50),
            "history_around": (ids[mid - 20:mid + 21], True, True),
        }[name]
        actual = [row["id"] for row in result["messages"]]
        if actual != expected or result["has_more"] != more or result["has_newer"] != newer:
            raise ValueError(f"{name} 分页顺序或边界错误，期望 {expected}，实际 {actual}")
    elif name.startswith("search_"):
        sizes = {"search_rare": min(50, (rows + 3000) // 3001), "search_nohit": 0, "search_combined": 0}
        if len(result["messages"]) != sizes.get(name, 50):
            raise ValueError(f"{name} 搜索结果数量不符合预期")


async def measured(client, method, params):
    start = time.perf_counter_ns()
    result = await client.ok(method, **params)
    return start, time.perf_counter_ns(), result


async def burst(client, messages):
    pending = set()
    for params in messages:
        client.ident += 1
        pending.add(client.ident)
        request = dict(jsonrpc="2.0", id=client.ident, method="send_message", params=params)
        await client.ws.send(json.dumps(request))
    while pending:
        response = json.loads(await asyncio.wait_for(client.ws.recv(), 60))
        ident = response.get("id")
        if ident in pending:
            if "error" in response:
                raise ValueError(response["error"])
            pending.remove(ident)


async def concurrent(name, peers, writer, send, args):
    if name in ("pipeline_writes", "parallel_writes"):
        clients, size = ([writer], args.pipeline) if name == "pipeline_writes" else (peers, 20)
        batches = [burst(client, [send() for _ in range(size)]) for client in clients]
        start = time.perf_counter_ns()
        await asyncio.gather(*batches)
        ms = (time.perf_counter_ns() - start) / 1e6
        total = len(clients) * size
        return dict(connections=len(clients), messages=total, total_ms=ms, messages_per_s=1000 * total / ms)

    if name == "search_send_overlap":
        pairs = []
        for _ in range(args.samples + args.warmup):
            sample, result = await pipeline(peers[0], writer, dict(query="发布"), send())
            check_result("search_popular", result, None, args.rows)
            pairs.append(sample)
        pairs = pairs[args.warmup:]
        return dict(search_ms=summary([p["search_rpc"] for p in pairs]),
                    send_ms=summary([p["send_ack"] for p in pairs]),
                    overlapping=sum(p["submitted_before_search_response"] for p in pairs),
                    send_completed_before_search=sum(p["send_response_ns"] < p["search_response_ns"] for p in pairs),
                    samples=pairs)

    async def worker(client, method, params, repeats):
        spans = []
        for _ in range(repeats):
            start, end, result = await measured(client, method, params())
            if method == "search_all_messages":
                check_result("search_popular", result, None, args.rows)
            spans.append((start, end))
        return spans

    mixed = name == "reads_during_writes"
    tasks = [worker(c, "search_all_messages", lambda: dict(query="发布"), 10 if mixed else 5) for c in peers]
    if mixed:
        tasks.append(worker(writer, "send_message", send, 10))
    groups = await asyncio.gather(*tasks)
    writes = groups.pop() if mixed else []
    reads = [interval for group in groups for interval in group]
    elapsed = max(end for _, end in reads) - min(start for start, _ in reads)
    result = dict(connections=len(peers), searches=len(reads), searches_per_s=len(reads) * 1e9 / elapsed,
                  latency_ms=summary([(end - start) / 1e6 for start, end in reads]))
    if mixed:
        result.update(send_ms=summary([(end - start) / 1e6 for start, end in writes]),
                      overlapping=sum(any(a < end and start < b for a, b in reads) for start, end in writes),
                      read_intervals_ns=reads, write_intervals_ns=writes)
    return result


async def benchmark(binary, args):
    results = {}
    async with fixture(str(binary.resolve()), max_queue=1024) as (db, login, client, _, direct, _):
        seed(db, args.rows)
        ids = seed_direct(db, direct, args.direct)
        counter = count(1000)

        def send():
            ident = next(counter)
            return dict(conversation=direct, text=f"基准消息 {ident} performance", client_id=ident)

        cases = {
            "sync": ("sync", dict(since=0)),
            "history_page": ("get_messages", dict(conversation=direct)),
            "history_before": ("get_messages", dict(conversation=direct, before=ids[len(ids) // 2])),
            "history_after": ("get_messages", dict(conversation=direct, after=ids[len(ids) // 2 - 1])),
            "history_around": ("get_messages", dict(conversation=direct, around=ids[len(ids) // 2])),
            "search_popular": ("search_all_messages", dict(query="发布")),
            "search_rare": ("search_all_messages", dict(query="稀有")),
            "search_nohit": ("search_all_messages", dict(query="没有匹配")),
            "search_deep": ("search_all_messages", dict(query="发布", before=args.rows // 10)),
            "search_combined": ("search_all_messages", dict(query="没有匹配", category="links", sender=1)),
            "send_message": ("send_message", None),
        }
        peers = []
        for name in CASES:
            if args.case and name not in args.case:
                continue
            if name in cases:
                method, params = cases[name]
                timings = []
                for _ in range(args.samples + args.warmup):
                    start, end, result = await measured(client, method, send() if params is None else params)
                    check_result(name, result, ids, args.rows)
                    timings.append((end - start) / 1e6)
                data = summary(timings[args.warmup:])
            else:
                if not peers and name != "pipeline_writes":
                    peers = [await login("a", device) for device in "0123456789cd"[:args.parallel]]
                data = await concurrent(name, peers, client, send, args)
            results[name] = data
            brief = {key: value for key, value in data.items() if not isinstance(value, list)}
            print(json.dumps(dict(binary=str(binary), case=name, **brief)), flush=True)
    return results


async def run(args):
    check_sqlite()
    results = []
    for binary in args.binaries:
        results.append(dict(binary=str(binary), results=await benchmark(binary, args)))
    if args.out:
        settings = {k: v for k, v in vars(args).items() if k not in ("binaries", "out")}
        report = dict(python_sqlite=sqlite3.sqlite_version, settings=settings, latency_unit="ms", runs=results)
        args.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description="对比多个服务端，逐个使用独立数据库和本地回环连接")
    cli.add_argument("binaries", nargs="+", type=Path)
    cli.add_argument("--case", action="append", choices=CASES)
    cli.add_argument("--rows", type=int, default=40000)
    cli.add_argument("--direct", type=int, default=5000)
    cli.add_argument("--samples", type=int, default=20)
    cli.add_argument("--warmup", type=int, default=3)
    cli.add_argument("--pipeline", type=int, default=100)
    cli.add_argument("--parallel", type=int, choices=range(1, 13), default=8)
    cli.add_argument("--out", type=Path)
    args = cli.parse_args()
    if args.rows < 510 or args.direct < 100 or args.warmup < 0 or min(args.samples, args.pipeline) < 1:
        cli.error("群消息至少 510 条、私聊至少 100 条，样本和流水线长度为正，预热次数非负")
    asyncio.run(run(args))
