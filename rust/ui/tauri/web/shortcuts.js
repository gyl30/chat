function bindChatActions(dispatch) {
    const message = e => e.target.closest("article[data-message]")?.dataset.message;
    document.addEventListener("contextmenu", e => {
        const id = message(e);
        if (!id || !document.getSelection().isCollapsed) return;
        e.preventDefault();
        dispatch({type:"message_menu", message:id});
    });
    document.addEventListener("click", e => {
        const id = message(e);
        if (!id || !(e.ctrlKey || e.shiftKey) || !document.getSelection().isCollapsed) return;
        e.stopPropagation();
        e.preventDefault();
        dispatch({type:"select_message",message:id,extend:e.shiftKey});
    }, true);
    document.addEventListener("dblclick", event => {
        const id = message(event);
        if (!id || !event.target.closest(".bubble") || event.target.closest("button, [role=link]")
            || event.ctrlKey || event.shiftKey || event.altKey || event.metaKey || event.button !== 0) return;
        dispatch({type: "quick_reply", message: id});
    });
    bindRoomDrag(dispatch);
    bindPicturePreview(dispatch);
    document.addEventListener("click", event => {
        const picker = event.target.closest("[data-picker]");
        const draft = document.getElementById("draft");
        if (picker && draft) dispatch({type:"insert",mention:picker.dataset.picker === "mention",
            start:draft.selectionStart,end:draft.selectionEnd});
    });
    document.addEventListener("keydown", event => {
        if (event.key !== "Escape" || event.isComposing || event.target.id !== "room-search"
            || event.ctrlKey || event.shiftKey || event.altKey || event.metaKey || event.repeat) return;
        event.preventDefault();
        if (event.target.value) {
            event.target.value = "";
            event.target.dispatchEvent(new Event("input", {bubbles:true}));
        } else dispatch({type:"search_key",key:"escape"});
    }, true);
    const link = '.bubble p [role="link"]';
    document.addEventListener("click", event => {
        if (!event.detail || !event.target.closest(link)) return;
        const selection = document.getSelection();
        if (selection && !selection.isCollapsed && selection.containsNode(event.target, true)) {
            event.stopPropagation();
        }
    }, true);
    document.addEventListener("click", event => {
        const menu = document.querySelector(".account[open]");
        if (menu && (!menu.contains(event.target) || event.target.closest(".actions button"))) menu.open = false;
    });
    document.addEventListener("focusin", event => {
        const menu = document.querySelector(".account[open]");
        if (menu && !menu.contains(event.target)) menu.open = false;
    });
    document.addEventListener("keydown", event => {
        if (event.target.matches(link) && (event.key === "Enter" || event.key === " ")) {
            event.preventDefault();
            if (!event.repeat) event.target.click();
            return;
        }
        if (event.defaultPrevented || event.isComposing || event.metaKey) return;
        if (document.querySelector(".tool-page:not([hidden])")) {
            if (event.ctrlKey && !event.shiftKey && !event.altKey && /^[zycs]$/.test(event.key)) {
                const button = document.querySelector(`.tool-page button[data-editor-key="${event.key}"]`);
                if (button) {
                    event.preventDefault();
                    if (!event.repeat) button.click();
                }
            }
            if (event.key === "Escape" && !event.repeat) {
                event.preventDefault();
                document.getElementById("tool-back").click();
            }
            return;
        }
        if (event.target.id === "draft" && event.key === "Enter") {
            if (!event.altKey && !event.shiftKey && (event.ctrlKey || event.target.dataset.controlEnter !== "true")) {
                event.preventDefault();
                if (!event.repeat) event.target.form.requestSubmit();
            }
            return;
        }
        if (event.key === "Escape") {
            const menu = document.querySelector(".account[open]");
            if (menu) {
                menu.open = false;
                menu.querySelector("summary").focus();
                return;
            }
        }
        if (document.getElementById("timeline")?.getClientRects().length) {
            let action;
            if (!event.ctrlKey && !event.altKey && !event.shiftKey && !event.repeat) {
                if (event.key === "Escape") {
                    const cancel = document.querySelector(".confirm:not([hidden]) button");
                    if (cancel) cancel.click();
                    else action = {type:"escape"};
                }
                if (event.key === "ArrowUp" && event.target.id === "draft" && !event.target.value)
                    action = {type:"edit_last"};
            }
            if (event.ctrlKey && event.code === "KeyF") {
                action = event.shiftKey ? {type:"search"} : {type:"search_key",key:"scope"};
                if (!event.shiftKey) {
                    const search = document.getElementById("room-search");
                    if (search) {
                        search.value = "";
                        search.focus();
                    }
                }
            }
            if (event.key === "F3") action = {type:"search_key",key:event.shiftKey ? "previous":"next"};
            if (event.ctrlKey && event.altKey && event.code === "KeyA") action = {type:"capture"};
            if (event.ctrlKey && event.shiftKey && event.code === "KeyV") action = {type:"paste_picture"};
            if (action) {
                event.preventDefault();
                if (!event.repeat) dispatch(action);
                return;
            }
        }
        const tab = event.ctrlKey && !event.altKey && (event.key === "Tab" || event.code === "Tab");
        const arrow = event.altKey && !event.ctrlKey && !event.shiftKey &&
            (event.key === "ArrowUp" || event.key === "ArrowDown");
        if (!tab && !arrow) return;
        if (!document.getElementById("timeline")?.getClientRects().length ||
            document.querySelector(".confirm:not([hidden]), .account[open]")) return;
        event.preventDefault();
        dispatch({type:"adjacent", previous:tab ? event.shiftKey : event.key === "ArrowUp"});
    });
}

function bindPicturePreview(dispatch) {
    const preview = "img[data-picture-generation]";
    document.addEventListener("wheel", event => {
        if (!event.target.matches(preview) || !event.deltaY) return;
        event.preventDefault();
        dispatch({type: "tool_zoom", generation: Number(event.target.dataset.pictureGeneration),
            zoom_in: event.deltaY < 0});
    }, {passive: false});
    document.addEventListener("pointerdown", event => {
        const image = event.target;
        if (!image.matches(preview) || !event.isPrimary || event.button !== 0 || !image.naturalWidth) return;
        const generation = Number(image.dataset.pictureGeneration);
        const rect = image.getBoundingClientRect();
        const sample = e => [(e.clientX - rect.left) * image.naturalWidth / rect.width,
            (e.clientY - rect.top) * image.naturalHeight / rect.height];
        const start = sample(event);
        image.setPointerCapture(event.pointerId);
        image.onlostpointercapture = () => { image.onpointerup = null; };
        image.onpointerup = end => {
            if (end.pointerId !== event.pointerId) return;
            const finish = sample(end);
            if (start[0] !== finish[0] || start[1] !== finish[1]) {
                dispatch({type: "tool_stroke", generation, points: [start, finish]});
            }
        };
    });
}

function bindRoomDrag(dispatch) {
    let drag, suppressClick;
    const room = node => node?.closest("[data-room-key]");
    function finish() {
        drag?.target?.classList.remove("drop-target");
        drag = null;
    }
    document.addEventListener("pointerdown", e => {
        finish();
        suppressClick = false;
        const key = room(e.target)?.dataset.roomKey;
        if (e.button !== 0 || !key?.startsWith("r")) return;
        drag = {id:key.slice(1), pointer:e.pointerId, x:e.clientX, y:e.clientY};
    });
    document.addEventListener("pointermove", e => {
        if (drag?.pointer !== e.pointerId) return;
        if (!(e.buttons & 1)) return finish();
        if (!suppressClick && Math.hypot(e.clientX-drag.x,e.clientY-drag.y)<6) return;
        suppressClick = true;
        const target = room(document.elementFromPoint(e.clientX,e.clientY));
        drag.target?.classList.remove("drop-target");
        drag.target = target && /^[fr]/.test(target.dataset.roomKey) ? target : null;
        drag.target?.classList.add("drop-target");
    });
    document.addEventListener("pointerup", e => {
        if (drag?.pointer !== e.pointerId) return;
        const {id,target} = drag;
        finish();
        if (target && target === room(document.elementFromPoint(e.clientX,e.clientY)))
            dispatch({type:"drop_room",id,target:target.dataset.roomKey});
    });
    document.addEventListener("pointercancel", finish);
    window.addEventListener("blur", finish);
    document.addEventListener("click", e => {
        if (suppressClick && e.detail && room(e.target)) {
            e.stopPropagation();
            e.preventDefault();
        }
        suppressClick = false;
    }, true);
}
