import asyncio
from contextlib import AsyncExitStack
import hashlib
from pathlib import Path
import sys
import tempfile

from desktop import Desktop, until
from isolated import Store, chat, login, put

THEMES = {1: "daylight", 2: "midnight", 3: "xp", 4: "platinum", 5: "aqua"}
SENT, PLAYING, PAUSED = 0, 2, 3
INCOMING = dict(duration_ms=12400, waveform="".join(f"{(i * 37) % 256:02x}" for i in range(64)))


async def voice(ui, **params):
    return await ui.call("voice", **params)


async def bubbles(ui, check, label, **params):
    async def ready():
        state = await voice(ui, **params)
        return state if check(state["bubbles"]) else None

    return await until(ready, label)


async def record(ui, seconds):
    started = await voice(ui, action="record")
    assert started["enabled"], started
    state = await until(lambda: _recording(ui), "recording starts")
    assert not state["input"] and state["elapsed"] in ("0:00", "0:01"), state
    await asyncio.sleep(seconds)
    return await voice(ui)


async def _recording(ui):
    state = await voice(ui)
    return state if state["recording"] else None


def leftovers(root):
    return sorted(p.name for p in root.rglob("语音-*.m4a"))


async def send_incoming(b, conversation):
    data = b"\x00\x00\x00\x20ftypM4A display only"
    part = await b.ok(
        "begin_attachment",
        conversation=conversation,
        client_id=900,
        size=len(data),
        filename="voice.m4a",
        media_type="audio/mp4",
        checksum=hashlib.sha256(data).hexdigest(),
        voice=INCOMING,
    )
    await b.ok("confirm_attachment", upload=900, number=1, etag=put(part["url"], data))
    return await b.ok("finish_attachment", upload=900)


async def main(root, probe, shots):
    store = Store()
    with store.node(root / "silo") as (s3, storage):
        s3.create_bucket(Bucket=store.bucket)
        with chat(root / "voice.sqlite3", storage) as url:
            async with AsyncExitStack() as stack:
                a = await login(stack, url, "a", "a", True)
                b = await login(stack, url, "b", "b", True)
                await a.ok("send_friend_request", user=2)
                await b.ok("respond_friend_request", user=1, accept=True)
                direct = (await a.ok("open_direct_conversation", user=2))["conversation"]

                sender, receiver = Desktop(), Desktop()
                await sender.start(probe, root / "a", url, "a", 1)
                stack.push_async_callback(sender.stop)
                await receiver.start(probe, root / "b", url, "b", 2)
                stack.push_async_callback(receiver.stop)
                for ui in (sender, receiver):
                    await ui.wait("select", lambda r: r["ok"], conv=direct)

                idle = await voice(sender)
                assert idle["voice_button"] and not idle["send_button"] and not idle["recording"], idle
                await sender.call("send", text="草稿")
                typed = await voice(sender)
                assert typed["send_button"] and not typed["voice_button"], typed
                await sender.call("send", text="")
                print("PASS microphone button replaces send button only while the editor is empty", flush=True)

                state = await record(sender, 2.6)
                assert state["elapsed"] in ("0:02", "0:03"), state
                await voice(sender, action="finish")
                sent = await bubbles(sender, lambda rows: any(r["id"] and r["state"] == SENT for r in rows), "voice sent")
                mine = next(r for r in sent["bubbles"] if r["id"])
                assert 2000 <= mine["duration_ms"] <= 3600, mine
                assert len(mine["waveform"]) == 128 and len(set(mine["waveform"][i : i + 2] for i in range(0, 128, 2))) > 4, mine
                assert mine["text"].startswith("[语音] 0:0"), mine
                assert not sent["recording"] and sent["input"], sent
                history = (await b.ok("get_messages", conversation=direct))["messages"]
                stored = next(m for m in history if m["id"] == mine["id"])
                assert stored["attachment"]["media_type"] == "audio/mp4", stored
                assert stored["attachment"]["voice"] == dict(duration_ms=mine["duration_ms"], waveform=mine["waveform"]), stored
                await until(lambda: not leftovers(root / "a"), "recording file removed after upload")
                print(
                    f"PASS synthetic recording of {mine['duration_ms']} ms is encoded, uploaded and published with its waveform",
                    flush=True,
                )

                got = await bubbles(receiver, lambda rows: any(r["id"] == mine["id"] for r in rows), "voice received")
                theirs = next(r for r in got["bubbles"] if r["id"] == mine["id"])
                assert (theirs["duration_ms"], theirs["waveform"]) == (mine["duration_ms"], mine["waveform"]), theirs
                assert theirs["height"] >= 56, theirs
                print("PASS receiver bubble shows the sender's duration and waveform", flush=True)

                await voice(receiver, action="play", message=mine["id"])
                playing = await bubbles(
                    receiver,
                    lambda rows: any(r["id"] == mine["id"] and r["playback"] == PLAYING for r in rows),
                    "playback starts",
                )
                decoded = await until(
                    lambda: _decoded(receiver),
                    "QMediaPlayer loads the downloaded voice",
                )
                print(
                    f"PASS playback downloads the voice and QMediaPlayer reaches state {decoded['player_state']} "
                    f"(media status {decoded['media_status']}, duration {decoded['player_duration']} ms, "
                    f"position {decoded['player_position']} ms, error {decoded['player_error']!r})",
                    flush=True,
                )
                assert not decoded["player_error"] and decoded["player_duration"] > 2000, decoded
                advanced = await until(lambda: _advanced(receiver, mine["id"]), "playback position advances")
                await voice(receiver, action="play", message=mine["id"])
                paused = next(r for r in (await voice(receiver))["bubbles"] if r["id"] == mine["id"])
                assert paused["playback"] == PAUSED and paused["position"] >= advanced, paused
                await voice(receiver, action="play", message=mine["id"])
                await until(lambda: _finished(receiver, mine["id"]), "playback reaches the end")
                print(f"PASS playback advances past {advanced} ms, pauses, resumes and returns to idle at the end", flush=True)

                before = len((await voice(sender))["bubbles"])
                await record(sender, 0.4)
                await voice(sender, action="finish")
                short = await until(lambda: _notice(sender, "录音时间太短"), "short recording notice")
                assert len(short["bubbles"]) == before and not short["recording"] and short["input"], short
                await until(lambda: not leftovers(root / "a"), "short recording discarded")
                await record(sender, 1.2)
                cancelled = await voice(sender, action="cancel")
                assert not cancelled["recording"] and cancelled["input"], cancelled
                await asyncio.sleep(0.5)
                assert len((await voice(sender))["bubbles"]) == before
                await until(lambda: not leftovers(root / "a"), "cancelled recording discarded")
                print("PASS recordings under one second and cancelled recordings are discarded", flush=True)

                assert (await a.ok("block_user", user=2)) == dict(changed=True)
                blocked = await until(lambda: _button(sender, False), "microphone disabled while blocked")
                assert not blocked["voice_button"], blocked
                assert (await a.ok("unblock_user", user=2)) == dict(changed=True)
                await until(lambda: _button(sender, True), "microphone enabled after unblock")
                print("PASS microphone is disabled together with sending while the peer is blocked", flush=True)

                incoming = await send_incoming(b, direct)
                await bubbles(sender, lambda rows: any(r["id"] == incoming["id"] for r in rows), "incoming voice on sender")
                shots.mkdir(parents=True, exist_ok=True)
                await until(lambda: _notice(sender, ""), "notices dismissed before screenshots")
                for appearance, name in THEMES.items():
                    await voice(sender, action="theme", appearance=appearance)
                    await voice(receiver, action="theme", appearance=appearance)
                    await voice(receiver, action="play", message=mine["id"])
                    await until(lambda: _advanced(receiver, mine["id"]), "playback for screenshot")
                    await asyncio.sleep(0.6)
                    assert (await receiver.call("grab", path=str(shots / f"voice-bubble-{name}.png")))["ok"]
                    await until(lambda: _finished(receiver, mine["id"]), "playback for screenshot ends")
                    await record(sender, 1.3)
                    assert (await sender.call("grab", path=str(shots / f"voice-recording-{name}.png")))["ok"]
                    await voice(sender, action="cancel")
                    await until(lambda: _idle(sender), "recording cancelled after screenshot")
                print(f"PASS voice bubbles and recording bar captured for {len(THEMES)} themes in {shots}", flush=True)


async def _decoded(ui):
    state = await voice(ui)
    return state if state["player_duration"] > 0 or state["player_error"] else None


async def _advanced(ui, message):
    state = await voice(ui)
    row = next(r for r in state["bubbles"] if r["id"] == message)
    return row["position"] if row["playback"] == PLAYING and row["position"] > 0 else None


async def _finished(ui, message):
    state = await voice(ui)
    row = next(r for r in state["bubbles"] if r["id"] == message)
    return state if row["playback"] == 0 and state["player_state"] == 0 else None


async def _notice(ui, text):
    state = await voice(ui)
    return state if state["notice"] == text else None


async def _button(ui, enabled):
    state = await voice(ui)
    return state if state["voice_button"] == enabled else None


async def _idle(ui):
    state = await voice(ui)
    return state if not state["recording"] and state["input"] else None


if __name__ == "__main__":
    shots = Path(sys.argv[2]) if len(sys.argv) > 2 else None
    with tempfile.TemporaryDirectory(prefix="chat-voice-desktop-") as directory:
        asyncio.run(main(Path(directory), sys.argv[1], shots or Path(directory) / "shots"))
