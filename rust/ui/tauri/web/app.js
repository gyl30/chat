"use strict";

const byId = id => document.getElementById(id);
const show = (id, visible) => byId(id).hidden = !visible;
const label = (id, text) => byId(id).textContent = text;

function element(tag, className, text = "") {
    const node = document.createElement(tag);
    node.className = className;
    node.textContent = text;
    return node;
}

function avatar({initial, avatar_index}, node = element("span", "avatar")) {
    node.setAttribute("aria-hidden", "true");
    node.style.backgroundColor = `var(--avatar-${avatar_index})`;
    node.textContent = initial;
    return node;
}

function description(title, subtitle) {
    const group = element("div", "grow");
    group.append(element("strong", "", title), element("small", "", subtitle));
    return group;
}

function list(id, items, render, empty) {
    const nodes = items.map(render);
    if (!nodes.length) nodes.push(element("div", "empty", empty));
    byId(id).replaceChildren(...nodes);
}

const feed = view => [...view.messages, ...view.sending];

function updateMessages(previous) {
    const container = byId("messages");
    const messages = feed(state);
    const shown = new Set(messages.filter(message => message.picture === "").map(message => message.id));
    for (const id of pictures.keys()) if (!shown.has(id)) pictures.delete(id);
    if (!previous?.length || !messages.length || previous[0].id !== messages[0].id) {
        list("messages", messages, messageBubble, state.active === "0" ? "可在公开频道中订阅或创建频道"
            : state.loading ? "正在加载…" : "暂无消息");
        return;
    }
    while (container.childElementCount > messages.length) container.lastElementChild.remove();
    messages.forEach((row, i) => {
        const prior = previous[i];
        if (!prior) container.append(messageBubble(row));
        else if (JSON.stringify(row) !== JSON.stringify(prior)) {
            container.children[i].replaceWith(messageBubble(row));
        }
    });
}

function roomButton(room) {
    const button = element("button", room.selected || (room.id !== "0" && room.id === state.active) ? "room bar active" : "room bar");
    const picture = element("span", "room-avatar");
    picture.append(avatar(room));
    if (room.peer_online) {
        const dot = element("span", "peer-online");
        dot.setAttribute("role", "img");
        dot.setAttribute("aria-label", "在线");
        picture.append(dot);
    }
    const meta = element("div", "room-meta");
    meta.append(element("time", "", room.time));
    if (room.unread_label) meta.append(element("b", "", room.unread_label));
    button.append(picture, description(room.title, room.preview || (room.channel ? "频道" : "")), meta);
    button.onclick = async () => {
        if (await update({type:"sidebar",key:room.key})) directory(false);
    };
    button.dataset.roomKey = room.key;
    if (room.selected) button.dataset.selected = "true";
    return button;
}

function channelRow(channel) {
    const row = element("div", "bar channel");
    const button = element("button", channel.subscribed ? "quiet" : "", channel.subscribed ? "打开" : "订阅");
    button.onclick = () => channel.subscribed ? openRoom(channel.id) : update({type: "subscribe", id: channel.id});
    row.append(description(channel.title, channel.detail), button);
    return row;
}

function receiptIcon(receipt) {
    const read = receipt === "read";
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("class", read ? "receipt read" : "receipt");
    svg.setAttribute("role", "img");
    svg.setAttribute("aria-label", read ? "已读" : "已发送");
    const path = document.createElementNS(svg.namespaceURI, "path");
    path.setAttribute("d", read ? "M0 5l3 3 5-6 M5 5l3 3 5-6" : "M5 5l3 3 5-6");
    svg.append(path);
    return svg;
}

// 气泡会因已读、编辑等变化重建，已取得的图片保留到离开会话。
const pictures = new Map();

function pictureFrame(message) {
    const button = element("button", "picture", message.picture);
    button.setAttribute("aria-label", "查看图片");
    button.onclick = event => {
        if (!event.ctrlKey && !event.shiftKey && !event.metaKey) update({type: "open_picture", message: message.id});
    };
    if (message.picture !== "") return button;
    const image = element("img", "");
    image.alt = "";
    button.append(image);
    const known = pictures.get(message.id);
    if (known) image.src = known;
    else window.__TAURI__.core.invoke("picture", {message: message.id}).then(uri => {
        if (!uri) return;
        pictures.set(message.id, uri);
        image.src = uri;
    });
    return button;
}

function messageBubble(message) {
    const item = element("article", message.mine ? "mine" : "");
    item.dataset.message = message.id;
    if (message.attached) item.classList.add("attached");
    if (message.id === state.first_unread) item.append(element("div", "day", "未读消息"));
    if (message.day) item.append(element("div", "day", message.day));

    const row = element("div", "message");
    if (message.show_avatar) row.append(avatar(message));
    const bubble = element("div", "bubble");
    if (message.reply_to !== "0") {
        const quote = element("button","quiet quote-jump","↩ 查看引用");
        quote.onclick = () => update({type:"locate",id:state.active,message:message.reply_to});
        bubble.append(quote);
    }
    if (message.heading) bubble.append(element("strong", "sender", message.heading));
    if (message.picture !== null) bubble.append(pictureFrame(message));
    const body = element("p", "");
    for (const run of message.rich.runs) {
        const classes = ["bold", "italic", "strike", "code", "quote"].filter(key => run[key]).join(" ");
        const piece = element("span", classes, run.text);
        if (run.link !== null) {
            piece.setAttribute("role", "link");
            piece.tabIndex = 0;
            piece.onclick = () => update({type: "review_link", id: message.id, index: run.link});
        }
        body.append(piece);
    }
    if (message.time || message.activity || message.receipt) {
        const stamp = element("time", "", [message.activity, message.time].filter(Boolean).join("  "));
        if (message.receipt) stamp.append(receiptIcon(message.receipt));
        body.append(stamp);
    }
    bubble.append(body);
    row.append(bubble);
    item.append(row);
    return item;
}

function directory(visible) {
    show("directory", visible);
    show("chat", !visible);
    show("confirm", false);
    byId("creation").open = false;
    if (visible) byId("query").focus();
    else byId("draft").focus();
}

function render(next, revision) {
    const previous = state;
    state = next;
    const loggedIn = state.user !== "0";
    show("entry", !loggedIn);
    show("workspace", loggedIn && !state.tools.title);
    renderTools(state.tools, previous?.tools);
    show("notice", state.notice);
    label("reason", state.notice);

    if (previous?.user !== state.user) {
        byId("server").value = state.server;
        byId("username").value = state.username;
        byId("recent").replaceChildren(new Option("最近账号", ""),
            ...state.recent_accounts.map(name => new Option(name, name)));
        registration(false);
        byId("query").value = "";
        byId("room-search").value = "";
        document.querySelector(".account").open = false;
        byId("newTitle").value = "";
        if (!loggedIn) byId("username").focus();
    }
    for (const control of byId("login").elements) control.disabled = state.connecting;
    label("submit", state.connecting ? "连接中…" : byId("repeat").hidden ? "登录" : "创建账号");
    if (previous?.background !== state.background) {
        const timeline = byId("timeline");
        if (previous) timeline.classList.remove("wallpaper-" + previous.background);
        timeline.classList.add("wallpaper-" + state.background);
    }
    const switched = previous?.active !== state.active || previous?.user !== state.user;
    const draft = byId("draft");
    draft.dataset.controlEnter = String(state.control_enter);
    draft.placeholder = state.control_enter ? "输入消息，Ctrl+Enter 发送" : "输入消息，Enter 发送";
    if ((switched || revision === edits) && draft.value !== state.draft) draft.value = state.draft;
    show("composer", state.writable);
    show("reply", state.writable && !!state.reply_preview);
    label("reply-text", state.reply_preview);
    show("readOnly", !state.writable);
    label("readOnly", state.read_only_hint);
    byId("send").disabled = !state.writable;
    if (switched) {
        byId("timeline").dataset.room = state.active;
        directory(false);
        byId("timeline").scrollTop = 0;
    }
    if (!loggedIn && previous?.user === "0") return;
    label("account", state.username);
    label("status", state.online ? "在线" : "正在重连…");
    const rooms = state.sidebar;
    list("rooms", rooms, roomButton, state.rooms.length ? "没有匹配的会话" : "暂无会话");
    if (switched || rooms.some(r=>r.selected)) byId("rooms").querySelector(rooms.some(r=>r.selected) ? "[data-selected]" : ".active")?.scrollIntoView({ block: "nearest" });
    list("channels", state.channels, channelRow, "暂无公开频道");
    show("more", state.more_channels);
    show("room-avatar", state.active !== "0");
    avatar(state, byId("room-avatar"));
    label("title", state.title || "请选择会话");
    label("subtitle", state.subtitle);
    show("pin", !!state.pin);
    if (state.pin) {
        const {summary, message, can_unpin} = state.pin;
        const id = state.active;
        label("pin-jump", summary);
        byId("pin-jump").disabled = byId("unpin").disabled = !state.online;
        byId("pin-jump").onclick = () => update({type: "locate", id, message});
        show("unpin", can_unpin);
        byId("unpin").onclick = () => update({type: "unpin", message});
    } else {
        label("pin-jump", "");
    }
    show("leave", state.channel);
    label("proceed", state.owner ? "删除频道" : "退订频道");
    label("prompt", state.owner ? "确定永久删除此频道？" : "确定退订此频道？");
    show("history", state.more_history);
    Object.assign(byId("timeline").dataset, {revision:String(state.anchor_revision),anchor:state.anchor,offset:state.anchor_offset});
    show("newer",state.more_newer);
    show("latest",state.more_newer || state.can_go_back);
    show("go_back",state.can_go_back);
    show("selection_menu",!!state.selected.length);
    label("selection_menu","已选 " + state.selected.length);
    byId("markdown").setAttribute("aria-pressed",String(state.markdown));
    updateMessages(switched || previous?.first_unread !== state.first_unread ? null : previous && feed(previous));
    for (const row of byId("messages").children) row.classList.toggle("chosen",state.selected.includes(row.dataset.message));
}

let state;
let edits = 0;
let pending = Promise.resolve();
function update(action = null) {
    const active = state?.active ?? null;
    const revision = edits;
    pending = pending.then(async () => {
        // 打开工具页后，忽略在旧会话页面中排队的阅读上报和切换快捷键。
        if (state?.tools.title && (action?.type === "seen" || action?.type === "adjacent")) return false;
        const [accepted, next] = await window.__TAURI__.core.invoke("update", {action, active});
        if (next) render(next, revision);
        if (accepted && ["quick_reply","reply_to"].includes(action?.type)) byId("draft").focus();
        if (action?.type === "escape" && next?.active === "0") byId("room-search").focus();
        return accepted;
    }).catch(() => {
        label("reason", "无法更新聊天状态，请重新启动应用");
        show("notice", true);
        return false;
    });
    return pending;
}

async function openRoom(id) {
    if (await update({type: "open", id})) directory(false);
}

for (const id of ["emoji","mention"]) byId(id).dataset.picker = id;
bindChatActions(update);

byId("room-search").onkeydown = e => {
    const key = {ArrowDown:"down",ArrowUp:"up",Enter:"enter"}[e.key];
    if (!key || e.isComposing) return;
    e.preventDefault();
    update({type:"search_key",key});
};
let loginUsername = "";
function registration(enabled) {
    show("repeat", enabled);
    show("recent", !enabled && state.recent_accounts.length > 0);
    label("register", enabled ? "返回登录" : "注册");
    label("submit", enabled ? "创建账号" : "登录");
    byId("password").autocomplete = enabled ? "new-password" : "current-password";
    byId("password").placeholder = enabled ? "请输入密码" : "留空可恢复已有会话";
    byId("password").value = byId("confirmation").value = "";
}
byId("recent").onchange = event => {
    if (!event.target.value) return;
    byId("username").value = event.target.value;
    event.target.selectedIndex = 0;
    byId("password").value = "";
    byId("password").focus();
};
byId("register").onclick = () => {
    const entering = byId("repeat").hidden;
    const account = byId("username");
    if (entering) loginUsername = account.value;
    account.value = entering ? "" : loginUsername;
    registration(entering);
    account.focus();
    update({type: "dismiss"});
};
byId("login").onsubmit = async event => {
    event.preventDefault();
    if (byId("submit").disabled) return;
    byId("submit").disabled = byId("register").disabled = true;
    await update({
        type: "login",
        server: byId("server").value,
        username: byId("username").value,
        password: byId("password").value,
        confirmation: byId("repeat").hidden ? null : byId("confirmation").value,
    });
};
byId("cancel-reply").onclick = () => update({type:"reply_to",message:"0"});
byId("draft").oninput = event => {
    edits++;
    update({type: "edit", id: state.active, text: event.target.value});
};
let composing = false;
byId("draft").addEventListener("compositionstart", () => composing = true);
byId("draft").addEventListener("compositionend", () => composing = false);
// 未发出的正文放回输入框，接在等待期间新输入的内容之前。
function restoreDraft(id, text) {
    const draft = byId("draft");
    if (id !== state.active || draft.value === text) return;
    if (composing) {
        // 组字期间改写输入框会打断输入法。
        draft.addEventListener("compositionend", () => setTimeout(restoreDraft, 0, id, text), {once: true});
        return;
    }
    const {selectionStart, selectionEnd} = draft;
    draft.value = text + draft.value;
    draft.setSelectionRange(selectionStart + text.length, selectionEnd + text.length);
    draft.dispatchEvent(new Event("input", {bubbles: true}));
}
byId("composer").onsubmit = async event => {
    event.preventDefault();
    const draft = byId("draft");
    const text = draft.value;
    const active = state.active;
    if (!text.trim() || byId("send").disabled) return;
    byId("send").disabled = true;
    // 立即清空，否则等待结果时输入的内容会接在已发送的正文后面。
    draft.value = "";
    edits++;
    const accepted = await update({type: "send", text});
    if (active !== state.active) return;
    // 草稿需要确认时操作会被接受，但正文尚未发出。
    if (!accepted || state.draft === text) restoreDraft(active, text);
    if (accepted) draft.focus();
};
byId("room-search").oninput = event => {
    update({type: "filter_rooms", query: event.target.value});
};
byId("discover").onclick = () => {
    directory(true);
    update({type: "discover", query: byId("query").value});
};
byId("search").onsubmit = event => {
    event.preventDefault();
    update({type: "discover", query: byId("query").value});
};
byId("create").onsubmit = async event => {
    event.preventDefault();
    const input = byId("newTitle");
    const title = input.value;
    if (await update({type: "create", title}) && input.value === title) input.value = "";
};
byId("back").onclick = () => directory(false);
byId("leave").onclick = () => show("confirm", true);
byId("cancel").onclick = () => show("confirm", false);
byId("proceed").onclick = () => {
    show("confirm", false);
    update({type: state.owner ? "delete_channel" : "unsubscribe"});
};
for (const [id, type] of Object.entries({
    newer:"newer", go_back:"go_back", latest:"latest", selection_menu:"selection_menu",
    markdown:"markdown", attach:"attach",
    dismiss: "dismiss", logout: "logout", refresh: "refresh", history: "history", more: "more_channels", tools: "tools"
})) byId(id).onclick = () => {
    update({type});
};

async function poll() {
    await update();
    requestAnimationFrame(() => {
        const metrics = visibleMessage();
        if (!metrics || state.tools.title) return;
        const [id,top,offset,bottom,message] = metrics.split(":");
        if (id !== state.active) return;
        update({type:"viewport",id,top,offset:Number(offset),bottom:bottom === "true"});
        if (message !== "0") update({type:"seen",id,message});
    });
    setTimeout(poll, 140);
}
const appearance = byId("appearance");
let ruleCount = 0;
async function applyTheme(index) {
    appearance.disabled = true;
    try {
        const data = await window.__TAURI__.core.invoke("appearance", {index});
        const sheet = document.querySelector('link[rel="stylesheet"]').sheet;
        for (let i = 0; i < ruleCount; i++) sheet.deleteRule(0);
        data.rules.forEach((rule, i) => sheet.insertRule(rule, i));
        ruleCount = data.rules.length;
        if (!appearance.length) data.labels.forEach(name => appearance.add(new Option(name)));
        appearance.selectedIndex = data.index;
    } catch (error) {
        label("reason", String(error));
        show("notice", true);
    } finally {
        appearance.disabled = false;
    }
}
appearance.onchange = () => applyTheme(appearance.selectedIndex);
applyTheme(null).then(poll);
