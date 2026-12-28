function visibleMessage() {
    const view = document.getElementById("timeline");
    if (!view || !view.clientHeight || document.hidden || !document.hasFocus() ||
        document.querySelector(".confirm:not([hidden]), .account[open], .tool-page:not([hidden])")) return null;
    const {room, revision, anchor, offset} = view.dataset;
    const bounds = view.getBoundingClientRect();
    if (view.dataset.applied !== revision) {
        if (anchor === "0") view.scrollTop = 0;
        else {
            const target = view.querySelector('article[data-message="' + anchor + '"]');
            if (!target) return null;
            view.scrollTop += target.getBoundingClientRect().top - bounds.top - Number(offset);
        }
        view.dataset.applied = revision;
    }
    let top, delta, seen = "0";
    for (const row of view.querySelectorAll("article[data-message]")) {
        const box = row.getBoundingClientRect();
        if (!box.height || box.bottom <= bounds.top) continue;
        if (box.top >= bounds.bottom) break;
        if (!top) {
            top = row.dataset.message;
            delta = Math.round(box.top - bounds.top);
        }
        if (box.bottom <= bounds.bottom + 1) seen = row.dataset.message;
    }
    return top ? [room, top, delta, Math.abs(view.scrollTop) <= 1, seen].join(":") : null;
}
