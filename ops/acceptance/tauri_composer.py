import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

WEB = Path(__file__).resolve().parents[2] / "rust/ui/tauri/web"

BRIDGE = r"""
(() => {
    const drafts = {1: "", 2: ""};
    const state = {
        user: "9", username: "tester", server: "", recent_accounts: [], connecting: false, online: true,
        tools: {title: "", rows: [], generation: 0}, notice: "", background: "plain",
        active: "1", draft: "", control_enter: false, writable: true, reply_preview: "", read_only_hint: "",
        rooms: [1, 2], channels: [], more_channels: false, title: "会话", subtitle: "", initial: "A",
        avatar_index: 0, pin: null, owner: false, channel: false, more_history: false, more_newer: false,
        can_go_back: false, anchor: "0", anchor_offset: 0, anchor_revision: 0, first_unread: "0",
        selected: [], markdown: false, loading: false, messages: [], sending: [],
        sidebar: [1, 2].map(id => ({id: String(id), key: "r" + id, title: "会话" + id, preview: "", time: "",
            initial: "A", avatar_index: 0, unread_label: "", selected: false})),
    };
    const waiting = [];
    const bridge = window.bridge = {
        state, sent: [], opened: [], pictures: [], mode: "accept", hold: false, dirty: true,
        held: () => waiting.length,
        release() { bridge.hold = false; waiting.splice(0).forEach(resume => resume()); },
        fail_queue(text) { if (!state.draft) { state.draft = text; bridge.dirty = true; } },
    };
    function apply(action) {
        if (!action) {
            const dirty = bridge.dirty;
            bridge.dirty = false;
            return [false, dirty];
        }
        if (action.type === "edit") {
            const changed = action.id === state.active && action.text !== state.draft;
            if (changed) state.draft = action.text;
            return [changed, false];
        }
        if (action.type === "open_picture") {
            bridge.opened.push(action.message);
            return [true, false];
        }
        if (action.type === "sidebar") {
            drafts[state.active] = state.draft;
            state.active = action.key.slice(1);
            state.draft = drafts[state.active];
            return [true, true];
        }
        if (action.type === "send") {
            if (bridge.mode === "throw") throw new Error("bridge");
            state.draft = action.text;
            if (bridge.mode === "reject") return [false, true];
            if (bridge.mode === "accept") {
                bridge.sent.push(action.text);
                state.draft = "";
            }
            return [true, true];
        }
        return [false, false];
    }
    window.__TAURI__ = {core: {async invoke(name, {action, message}) {
        if (name === "appearance") return {rules: [], labels: ["浅色"], index: 0};
        if (name === "picture") {
            bridge.pictures.push(message);
            return "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
        }
        const [accepted, changed] = apply(action);
        const reply = [accepted, changed ? structuredClone(state) : null];
        if (bridge.hold) await new Promise(resume => waiting.push(resume));
        return reply;
    }}};
})();
"""


class Page:
    def __init__(self, chrome, profile):
        command_read, self.commands = os.pipe()
        self.replies, reply_write = os.pipe()

        def pipes():
            source, target = os.dup2(command_read, 60), os.dup2(reply_write, 61)
            os.dup2(source, 3)
            os.dup2(target, 4)

        self.process = subprocess.Popen(
            [chrome, "--headless=new", "--remote-debugging-pipe", f"--user-data-dir={profile}", "--no-first-run",
             "--disable-gpu", "--disable-background-networking", "--disable-component-update", "about:blank"],
            preexec_fn=pipes, close_fds=False, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        os.close(command_read)
        os.close(reply_write)
        self.ident = 0
        self.buffer = b""
        self.session = None
        target = self.call("Target.createTarget", url="about:blank")["targetId"]
        self.session = self.call("Target.attachToTarget", targetId=target, flatten=True)["sessionId"]
        self.call("Page.enable")
        self.call("Page.addScriptToEvaluateOnNewDocument", source=BRIDGE)

    def call(self, method, **params):
        self.ident += 1
        message = dict(id=self.ident, method=method, params=params)
        if self.session:
            message["sessionId"] = self.session
        os.write(self.commands, json.dumps(message).encode() + b"\0")
        while True:
            while b"\0" not in self.buffer:
                data = os.read(self.replies, 65536)
                if not data:
                    raise RuntimeError("Chrome 已退出")
                self.buffer += data
            raw, self.buffer = self.buffer.split(b"\0", 1)
            reply = json.loads(raw)
            if reply.get("id") == self.ident:
                assert "error" not in reply, reply
                return reply["result"]

    def run(self, code):
        result = self.call("Runtime.evaluate", expression=code, returnByValue=True, awaitPromise=True)
        assert "exceptionDetails" not in result, result
        return result["result"].get("value")

    def wait(self, code):
        end = time.monotonic() + 5
        while not self.run(code):
            assert time.monotonic() < end, f"等待超时：{code}"
            time.sleep(0.01)

    def open(self):
        self.call("Page.navigate", url=(WEB / "index.html").as_uri())
        self.wait("!!window.bridge && !document.getElementById('composer')?.hidden && document.hasFocus()"
                  " && document.activeElement?.id === 'draft'")

    def type(self, text):
        self.call("Input.insertText", text=text)

    def enter(self):
        for kind in ("rawKeyDown", "keyUp"):
            self.call("Input.dispatchKeyEvent", type=kind, key="Enter", code="Enter", windowsVirtualKeyCode=13)

    def hold(self, mode="accept"):
        self.run("pending")
        self.run(f"bridge.mode = '{mode}'; bridge.hold = true; 0")

    def release(self):
        self.wait("bridge.held() > 0")
        self.run("bridge.release(); 0")
        self.settle()

    def settle(self):
        self.run("(async () => { for (let i = 0; i < 4; i++) { await pending; await new Promise(r => setTimeout(r, 5)); } })()")

    @property
    def value(self):
        return self.run("document.getElementById('draft').value")

    @property
    def draft(self):
        return self.run("bridge.state.draft")

    @property
    def sent(self):
        return self.run("bridge.sent")

    def close(self):
        self.process.terminate()
        self.process.wait(timeout=10)


def typing_after_enter_is_kept(page):
    page.type("第一条")
    page.hold()
    page.enter()
    page.type("第二")
    page.release()
    assert (page.value, page.draft, page.sent) == ("第二", "第二", ["第一条"])
    page.type("条")
    page.settle()
    assert (page.value, page.draft) == ("第二条", "第二条")


def older_reply_does_not_bring_sent_text_back(page):
    page.type("第一条")
    page.settle()
    page.run("bridge.hold = true; bridge.dirty = true; 0")
    page.wait("bridge.held() > 0")
    page.enter()
    page.run("bridge.release(); bridge.hold = true; 0")
    page.wait("bridge.held() > 0")
    page.type("第二条")
    page.release()
    assert (page.value, page.draft, page.sent) == ("第二条", "第二条", ["第一条"])


def rejected_text_returns(page):
    page.type("第一条")
    page.hold("reject")
    page.enter()
    page.release()
    assert (page.value, page.draft, page.sent) == ("第一条", "第一条", [])


def rejected_text_joins_later_typing(page):
    page.type("第一条")
    page.hold("reject")
    page.enter()
    page.type("第二条")
    page.release()
    assert (page.value, page.draft) == ("第一条第二条", "第一条第二条")
    page.type("。")
    page.settle()
    assert page.value == page.draft == "第一条第二条。"


def broken_bridge_keeps_text(page):
    page.type("第一条")
    page.hold("throw")
    page.enter()
    page.run("bridge.release(); 0")
    page.settle()
    assert page.value == "第一条"


def later_queue_failure_restores_text(page):
    page.type("第一条")
    page.hold()
    page.enter()
    page.release()
    assert page.value == ""
    page.run("bridge.fail_queue('第一条'); 0")
    page.wait("document.getElementById('draft').value === '第一条'")


def draft_waiting_for_review_stays(page):
    page.type("第一条")
    page.hold("review")
    page.enter()
    page.release()
    assert (page.value, page.draft, page.sent) == ("第一条", "第一条", [])


def composition_survives(page, mode, expected):
    page.type("第一条")
    page.hold(mode)
    page.enter()
    page.run("window.ended = 0; document.addEventListener('compositionend', () => window.ended++); 0")
    page.call("Input.imeSetComposition", text="er", selectionStart=2, selectionEnd=2)
    page.release()
    assert page.run("window.ended") == 0, "输入法组字被中断"
    page.call("Input.imeSetComposition", text="erzi", selectionStart=4, selectionEnd=4)
    page.type("二")
    page.settle()
    assert (page.value, page.draft) == (expected, expected)


def composition_survives_success(page):
    composition_survives(page, "accept", "二")


def composition_survives_rejection(page):
    composition_survives(page, "reject", "第一条二")


def failure_stays_in_its_conversation(page):
    page.type("第一条")
    page.hold("reject")
    page.enter()
    page.run("document.querySelector('[data-room-key=r2]').click(); 0")
    page.release()
    assert page.value == ""
    page.run("document.querySelector('[data-room-key=r1]').click(); 0")
    page.wait("document.getElementById('draft').value === '第一条'")


def show_rows(page):
    page.run("""
        window.row = (id, text, time) => ({picture: null, id, reply_to: "0", heading: "", initial: "", avatar_index: 0, time, day: "",
            attached: false, show_avatar: false, body: text, activity: "", mine: true, receipt: null,
            rich: {runs: [{text, bold: false, italic: false, strike: false, code: false, quote: false, link: null}]}});
        window.show_rows = (messages, sending) => { Object.assign(bridge.state, {messages, sending}); bridge.dirty = true; };
        0
    """)


def picture_replaces_its_placeholder(page):
    show_rows(page)
    page.run("""
        window.picture = (hint, time) => ({...row("3", "", time), picture: hint});
        window.box = () => { const box = document.querySelector("#messages .picture").getBoundingClientRect();
            return [box.width, box.height].join("×"); };
        show_rows([picture("正在加载图片…", "10:00")], []); 0
    """)
    page.wait("document.querySelector('#messages .picture')?.textContent === '正在加载图片…'")
    assert page.run("box()") == "240×180" and not page.run("bridge.pictures.length")
    page.run("show_rows([picture('', '10:00')], []); 0")
    page.wait("document.querySelector('#messages .picture img')?.complete && bridge.pictures.join() === '3'")
    assert page.run("box()") == "240×180", "图片加载后尺寸改变"
    page.run("show_rows([picture('', '10:01')], []); 0")
    page.wait("document.querySelector('#messages time').textContent === '10:01'")
    assert page.run("document.querySelector('#messages .picture img').src.startsWith('data:')")
    assert page.run("bridge.pictures.length") == 1, "气泡重建时重复取图"
    page.run("document.querySelector('#messages .picture').click(); 0")
    page.wait("bridge.opened.join() === '3'")


def unsent_messages_follow_delivered_ones(page):
    show_rows(page)
    page.run("""
        window.shown = () => [...document.querySelectorAll("#messages article")].map(item =>
            item.querySelector("p span").textContent + " " + item.querySelector("time").textContent);
        show_rows([row("3", "已送达", "10:00")], [row("-5", "新消息", "正在发送")]); 0
    """)
    page.wait("shown().join('|') === '已送达 10:00|新消息 正在发送'")
    page.run("window.first = document.querySelector('[data-message=\"3\"]');"
             "show_rows([row('3', '已送达', '10:00')], [row('-5', '新消息', '发送失败')]); 0")
    page.wait("shown()[1] === '新消息 发送失败'")
    page.run("show_rows([row('3', '已送达', '10:00'), row('4', '新消息', '10:01')], []); 0")
    page.wait("shown().join('|') === '已送达 10:00|新消息 10:01'")
    assert page.run("first.isConnected"), "已送达的气泡不应重建"


CASES = (
    typing_after_enter_is_kept,
    older_reply_does_not_bring_sent_text_back,
    rejected_text_returns,
    rejected_text_joins_later_typing,
    broken_bridge_keeps_text,
    later_queue_failure_restores_text,
    draft_waiting_for_review_stays,
    composition_survives_success,
    composition_survives_rejection,
    failure_stays_in_its_conversation,
    picture_replaces_its_placeholder,
    unsent_messages_follow_delivered_ones,
)


def main(chrome):
    failed = 0
    with tempfile.TemporaryDirectory(prefix="chat-chrome-", ignore_cleanup_errors=True) as profile:
        page = Page(chrome, profile)
        try:
            for case in CASES:
                page.open()
                try:
                    case(page)
                    print("PASS", case.__name__)
                except AssertionError as error:
                    failed += 1
                    print("FAIL", case.__name__, str(error) or (page.value, page.draft, page.sent))
        finally:
            page.close()
    return failed


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="在无界面 Chrome 中运行 Tauri 的真实页面，用可暂停的桥接检查发送与继续输入的先后顺序。")
    parser.add_argument("--chrome", default="google-chrome")
    raise SystemExit(1 if main(parser.parse_args().chrome) else 0)
