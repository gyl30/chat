"use strict";

function toolRow({kind, label, detail, shortcut}, index, generation, zoomable) {
    if (kind === "field" || kind === "text" || kind === "secret") {
        const row = element("label", "tool-field", label);
        const input = element(kind === "text" ? "textarea" : "input", "");
        if (kind === "text") input.rows = 5;
        else input.type = kind === "secret" ? "password" : "text";
        input.autocomplete = "off";
        input.spellcheck = false;
        input.value = detail;
        input.oninput = () => update({type: "tool_input", generation, index, text: input.value});
        row.append(input);
        return row;
    }

    if (kind === "image" || kind === "canvas") {
        const preview = document.createElement("img");
        preview.alt = label;
        preview.src = detail;
        preview.style.maxWidth = "100%";
        if (kind === "canvas" && zoomable) {
            preview.dataset.pictureGeneration = generation;
            preview.draggable = false;
            return preview;
        }
        if (kind === "canvas") {
            preview.style.cursor = "crosshair";
            preview.style.touchAction = "none";
            const surface = document.createElement("div");
            surface.style.position = "relative";
            surface.style.justifySelf = "start";
            preview.style.display = "block";
            const overlay = document.createElement("img");
            overlay.alt = "";
            overlay.style.cssText = "position:absolute;inset:0;width:100%;height:100%;pointer-events:none";
            overlay.hidden = true;
            surface.append(preview, overlay);
            preview.draggable = false;
            let points = [];
            let painting = false;
            const paint = async () => {
                if (painting || points.length < 2) return;
                const drag = points;
                const count = drag.length;
                painting = true;
                try {
                    const src = await window.__TAURI__.core.invoke("stroke_preview", {generation, points: drag});
                    if (src && drag === points) {
                        overlay.src = src;
                        overlay.hidden = false;
                    }
                } finally {
                    painting = false;
                    if (points !== drag || count !== points.length) paint();
                }
            };
            const clear = () => { points = []; overlay.hidden = true; };
            const sample = event => {
                const rect = preview.getBoundingClientRect();
                return [(event.clientX - rect.left) * preview.naturalWidth / rect.width,
                    (event.clientY - rect.top) * preview.naturalHeight / rect.height];
            };
            preview.onpointerdown = event => {
                if (event.button !== 0 || !event.isPrimary) return;
                preview.setPointerCapture(event.pointerId);
                points = [sample(event)];
            };
            preview.onpointermove = event => {
                if (points.length && points.length < 8191 && event.isPrimary) {
                    points.push(sample(event));
                    paint();
                }
            };
            preview.onpointercancel = clear;
            preview.onpointerup = event => {
                if (!points.length || !event.isPrimary) return;
                points.push(sample(event));
                update({type: "tool_stroke", generation, points});
                clear();
            };
            return surface;
        }
        return preview;
    }
    const note = kind === "note";
    const row = note ? element("div", "tool-note")
        : element("button", kind === "danger" ? "danger" : "quiet");
    row.append(element("strong", "", label));
    if (detail) row.append(element("small", "", detail));
    if (shortcut) row.dataset.editorKey = shortcut;
    if (!note) row.onclick = () => update({type: "tool_click", generation, index});
    return row;
}

function renderTools(page, previous) {
    const panel = document.querySelector(".tool-page");
    const rows = byId("tool-rows");
    panel.hidden = !page.title;
    if (panel.hidden) {
        if (previous?.title) {
            rows.replaceChildren();
            document.querySelector(".account summary").focus();
        }
        return;
    }
    const {generation, title, busy, error} = page;
    label("tool-title", title);
    show("tool-busy", busy);
    label("tool-error", error);
    show("tool-error", error);
    // 仅翻页时重建输入框，后台轮询和错误提示不能重置输入或光标。
    if (!previous?.title || previous.generation !== generation) {
        byId("tool-back").onclick = () => update({type: "tool_back", generation});
        byId("tool-close").onclick = () => update({type: "tool_close", generation});
        rows.replaceChildren(...page.rows.map((row, index) => toolRow(row, index, generation, page.zoomable)));
        byId("tool-scroll").scrollTop = 0;
        byId("tool-title").focus();
    }
    for (const button of rows.querySelectorAll("button")) button.disabled = busy;
    for (const input of rows.querySelectorAll("input, textarea")) input.readOnly = busy;
}
