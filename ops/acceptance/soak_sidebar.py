"""Verify per-user folder membership and local collapse/search behavior."""

from soak_interactions import observe

FOLDER_NAME = "验收会话分类"


async def folder_slot(ui, plan, record, deadline):
    group, folder = plan["group"], plan["folder"]
    title = plan["title"]
    previous = (await ui.call("soak_state"))["conversation"]

    async def membership(wanted):
        item = await ui.call("sidebar_action", conversation=group)
        return item.get("membership") == wanted

    async def listed(wanted):
        return (title in (await ui.call("filter"))["names"]) == wanted

    if not await observe(lambda: membership(0), deadline):
        return
    record("unread_folder_move_intent", conversation=group, folder=folder)
    await ui.call("sidebar_action", conversation=group, action="移动到分组", destination=FOLDER_NAME)
    if not await observe(lambda: membership(folder), deadline):
        return
    record("unread_folder_moved", conversation=group, folder=folder)
    await ui.call("toggle_folder", folder=folder)
    if not await observe(lambda: listed(False), deadline):
        return
    record("unread_folder_collapsed", conversation=group, folder=folder)
    try:
        await ui.call("filter", query=title)
        if not await observe(lambda: listed(True), deadline):
            return
        record("unread_folder_search_visible", conversation=group, folder=folder)
    finally:
        await ui.call("filter", query="")
        await ui.call("toggle_folder", folder=folder)
    if await observe(lambda: membership(folder), deadline) and (await ui.call("soak_state"))["conversation"] == previous:
        record("unread_folder_restored", conversation=group, folder=folder)


def folder_matches(conn, plan, evidence):
    folder = plan["folder"]
    events = ("move_intent", "moved", "collapsed", "search_visible", "restored")
    if any(evidence[f"unread_folder_{event}"]["folder"] != folder for event in events):
        return False
    reader, writer = (plan[role]["user"] for role in ("reader", "writer"))
    grouped = dict(conn.execute("SELECT user_id,folder_id FROM conversation_members WHERE conversation_id=?", (plan["group"],)))
    name = conn.execute("SELECT name FROM conversation_folders WHERE id=? AND owner_id=?", (folder, reader)).fetchone()
    return name and name[0] == FOLDER_NAME and grouped.get(reader) == folder and writer in grouped and grouped[writer] is None
