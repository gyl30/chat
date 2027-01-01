use super::{DELETED, DENIED, GROUP_MISSING, check_blocks};
use crate::{Context, Error, RpcResult, View, now};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;

#[derive(PartialEq, Eq)]
enum Role {
    Member,
    Admin,
    Owner,
}

fn role(db: &Connection, group: i64, user: i64) -> Result<Option<Role>, Error> {
    Ok(db
        .prepare_cached(
            "SELECT c.owner_id=m.user_id,m.is_admin
        FROM conversations c JOIN conversation_members m ON c.id=m.conversation_id
        WHERE c.kind='group' AND c.id=? AND m.user_id=?",
        )?
        .query_row([group, user], |r| {
            Ok(if r.get::<_, bool>(0)? {
                Role::Owner
            } else if r.get::<_, bool>(1)? {
                Role::Admin
            } else {
                Role::Member
            })
        })
        .optional()?)
}

pub(crate) fn manager(ctx: &View<'_>, group: i64) -> Result<(), Error> {
    match role(ctx.db, group, ctx.user)?.ok_or(GROUP_MISSING)? {
        Role::Member => Err(DENIED),
        _ => Ok(()),
    }
}

fn check_contacts(ctx: &View<'_>, members: &[i64], creating: bool) -> Result<(), Error> {
    let mut contacts = ctx.db.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM contacts WHERE owner_id=?1 AND contact_id=?2 AND NOT EXISTS(SELECT 1 FROM bots WHERE user_id=?2)),
            EXISTS(SELECT 1 FROM users WHERE id=?2 AND deleted_at IS NOT NULL)",
    )?;
    let mut all_contacts = true;
    for &user in members {
        let (contact, deleted): (bool, bool) =
            contacts.query_row([ctx.user, user], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if deleted && !creating {
            return Err(DELETED);
        }
        all_contacts &= contact;
    }
    if !all_contacts {
        return Err(Error::Rpc(
            -32005,
            if creating {
                "User unavailable"
            } else {
                "Invitees must be your contacts"
            },
        ));
    }
    check_blocks(ctx.db, ctx.user, members)
}

pub(super) fn join(db: &Connection, group: i64, user: i64) -> Result<bool, Error> {
    Ok(db
        .prepare_cached(
            "INSERT INTO conversation_members(conversation_id,user_id,joined_message_id)
         VALUES(?1,?2,(SELECT coalesce(max(id),0) FROM messages WHERE conversation_id=?1))
         ON CONFLICT(conversation_id,user_id) DO NOTHING",
        )?
        .execute([group, user])?
        != 0)
}

pub(super) fn consume_request(db: &Connection, group: i64, user: i64) -> Result<bool, Error> {
    Ok(db
        .prepare_cached("DELETE FROM group_join_requests WHERE conversation_id=? AND user_id=?")?
        .execute([group, user])?
        != 0)
}

pub(super) fn create(ctx: &mut Context<'_>, title: String, members: Vec<i64>) -> RpcResult {
    check_contacts(ctx, &members, true)?;
    ctx.db.execute(
        "INSERT INTO conversations(kind,title,owner_id,activity) VALUES('group',?,?,?)",
        params![title, ctx.user, now()],
    )?;
    let group = ctx.db.last_insert_rowid();
    join(ctx.db, group, ctx.user)?;
    for user in members {
        join(ctx.db, group, user)?;
    }
    ctx.changed(group)?;
    Ok(json!({"conversation":group}))
}

pub(super) enum Change {
    Title(String),
    Description(String),
    Announcement(String),
    Approval(bool),
    Pin(Option<i64>),
    Mute(bool),
    MemberMute(i64, i64),
    Admin(i64, bool),
    Transfer(i64),
    Remove(i64),
    Leave,
    Invite(Vec<i64>),
}

fn target_role(db: &Connection, group: i64, user: i64) -> Result<Role, Error> {
    role(db, group, user)?.ok_or(Error::Rpc(-32005, "Member unavailable"))
}

fn set_admin(db: &Connection, group: i64, user: i64, admin: bool) -> Result<bool, Error> {
    let role = target_role(db, group, user)?;
    if role == Role::Owner {
        return Err(Error::Rpc(-32602, "The owner cannot be an administrator"));
    }
    if admin
        && db
            .prepare_cached("SELECT 1 FROM bots WHERE user_id=?")?
            .exists([user])?
    {
        return Err(DENIED);
    }
    if admin == (role == Role::Admin) {
        return Ok(false);
    }
    if admin
        && db.query_row(
            "SELECT count(*)>=3 FROM conversation_members
           WHERE conversation_id=? AND is_admin=1",
            [group],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(Error::Rpc(
            -32010,
            "At most three administrators are allowed",
        ));
    }
    db.execute(
        "UPDATE conversation_members SET is_admin=? WHERE conversation_id=? AND user_id=?",
        params![admin, group, user],
    )?;
    Ok(true)
}

fn mute(db: &Connection, group: i64, user: i64, seconds: i64) -> Result<bool, Error> {
    if target_role(db, group, user)? != Role::Member {
        return Err(DENIED);
    }
    let changed = if seconds == 0 {
        db.execute(
            "DELETE FROM group_member_mutes WHERE conversation_id=? AND user_id=?",
            [group, user],
        )?
    } else {
        let until = if seconds > 0 {
            now() + seconds * 1000
        } else {
            -1
        };
        db.execute(
            "INSERT INTO group_member_mutes(conversation_id,user_id,until) VALUES(?,?,?)
            ON CONFLICT(conversation_id,user_id) DO UPDATE SET until=excluded.until WHERE until<>excluded.until",
            [group, user, until],
        )?
    };
    Ok(changed != 0)
}

pub(super) fn change(ctx: &mut Context<'_>, group: i64, change: Change) -> RpcResult {
    use Change::*;
    let db = ctx.db;
    let actor = ctx.user;
    let own = role(db, group, actor)?.ok_or(GROUP_MISSING)?;
    match change {
        Leave if own == Role::Owner => {
            return Err(Error::Rpc(
                -32009,
                "The owner cannot leave without transferring ownership",
            ));
        }
        Leave => {}
        Admin(..) | Transfer(_) if own != Role::Owner => return Err(DENIED),
        _ if own == Role::Member => return Err(DENIED),
        Remove(user) | Transfer(user) if user == actor => {
            return Err(Error::Rpc(
                -32602,
                "Use leave_group to leave; ownership must be transferred to another administrator",
            ));
        }
        _ => {}
    }
    let (action, target) = match &change {
        Approval(true) => ("require_approval", 0),
        Approval(false) => ("open_join", 0),
        Title(_) => ("rename", 0),
        Description(_) => ("description", 0),
        Announcement(_) => ("announcement", 0),
        Pin(Some(_)) => ("pin", 0),
        Pin(None) => ("unpin", 0),
        Mute(true) => ("mute_all", 0),
        Mute(false) => ("unmute_all", 0),
        MemberMute(u, 0) => ("unmute", *u),
        MemberMute(u, _) => ("mute", *u),
        Admin(u, true) => ("promote", *u),
        Admin(u, false) => ("demote", *u),
        Transfer(u) => ("transfer", *u),
        Remove(u) => ("remove", *u),
        Leave => ("leave", actor),
        Invite(_) => ("invite", 0),
    };
    let changed = match change {
        Approval(required) => {
            db.execute(
                "UPDATE conversations SET join_approval=?2 WHERE id=?1 AND join_approval<>?2",
                params![group, required],
            )? != 0
        }
        Title(title) => {
            db.execute(
                "UPDATE conversations SET title=?2 WHERE id=?1 AND title<>?2",
                params![group, title],
            )? != 0
        }
        Description(text) => {
            db.execute(
                "UPDATE conversations SET description=?2 WHERE id=?1 AND description<>?2",
                params![group, text],
            )? != 0
        }
        Announcement(text) => {
            db.execute(
                "UPDATE conversations SET announcement=?2 WHERE id=?1 AND announcement<>?2",
                params![group, text],
            )? != 0
        }
        Pin(id) => {
            if let Some(m) = id {
                let visible = crate::messages::message(db, actor, m)?;
                if visible["conversation"] != group || visible["deleted"] == true {
                    return Err(Error::Rpc(-32007, "Message unavailable"));
                }
            }
            db.execute("UPDATE conversations SET pinned_message_id=?2 WHERE id=?1 AND pinned_message_id IS NOT ?2", params![group, id])? != 0
        }
        Mute(true) => {
            db.execute(
                "INSERT INTO group_mutes(conversation_id) VALUES(?) ON CONFLICT DO NOTHING",
                [group],
            )? != 0
        }
        Mute(false) => db.execute("DELETE FROM group_mutes WHERE conversation_id=?", [group])? != 0,
        MemberMute(user, seconds) => mute(db, group, user, seconds)?,
        Admin(user, admin) => set_admin(db, group, user, admin)?,
        Transfer(user) => {
            if target_role(db, group, user)? != Role::Admin {
                return Err(DENIED);
            }
            transfer_ownership(db, group, actor, user)?;
            true
        }
        Leave | Remove(_) => {
            let user = if let Remove(target) = change {
                let role = target_role(db, group, target)?;
                if role == Role::Owner || (own != Role::Owner && role == Role::Admin) {
                    return Err(DENIED);
                }
                target
            } else {
                actor
            };
            remove_membership(db, group, user)?;
            ctx.notify_all(
                [user],
                "conversation",
                json!({"conversation":group,"removed":true}),
            );
            true
        }
        Invite(people) => {
            let mut changed = false;
            check_contacts(ctx, &people, false)?;
            for user in people {
                if db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM group_bans WHERE conversation_id=? AND user_id=?)",
                    [group, user],
                    |r| r.get::<_, bool>(0),
                )? {
                    return Err(DENIED);
                }
                changed |= join(db, group, user)?;
                consume_request(db, group, user)?;
            }
            changed
        }
    };
    if changed {
        super::governance::audit(db, group, actor, action, target)?;
        ctx.changed(group)?;
    }
    Ok(json!({"changed":changed}))
}

pub(super) fn dissolve(ctx: &mut Context<'_>, group: i64) -> RpcResult {
    let owner = ctx.user;
    let db = ctx.db;
    match role(db, group, owner)? {
        Some(Role::Owner) => {}
        Some(_) => return Err(DENIED),
        None if db
            .prepare("SELECT 1 FROM dissolved_groups WHERE conversation_id=? AND owner_id=?")?
            .exists([group, owner])? =>
        {
            return Ok(json!({"changed":false}));
        }
        None => return Err(GROUP_MISSING),
    }
    erase_and_notify(ctx, group)
}

pub(crate) fn erase_and_notify(ctx: &mut Context<'_>, group: i64) -> RpcResult {
    let former = ctx.members(group)?;
    erase_group(ctx.db, group, ctx.user)?;
    ctx.notify_all(
        former,
        "conversation",
        json!({"conversation":group,"removed":true}),
    );
    Ok(json!({"changed":true}))
}

pub(crate) fn remove_membership(db: &Connection, group: i64, user: i64) -> Result<(), Error> {
    db.execute(
        "DELETE FROM conversation_members WHERE conversation_id=? AND user_id=?",
        [group, user],
    )?;
    Ok(())
}

pub(crate) fn transfer_ownership(
    db: &Connection,
    group: i64,
    owner: i64,
    successor: i64,
) -> Result<(), Error> {
    db.execute(
        "UPDATE conversation_members SET is_admin=1 WHERE conversation_id=? AND user_id=?",
        [group, owner],
    )?;
    db.execute(
        "UPDATE conversations SET owner_id=? WHERE id=?",
        [successor, group],
    )?;
    db.execute(
        "UPDATE conversation_members SET is_admin=0 WHERE conversation_id=? AND user_id=?",
        [group, successor],
    )?;
    Ok(())
}

pub(crate) fn erase_group(db: &Connection, group: i64, owner: i64) -> Result<(), Error> {
    db.execute(
        "INSERT INTO dissolved_groups(conversation_id,owner_id) VALUES(?,?)",
        [group, owner],
    )?;
    db.execute(
        "UPDATE attachment_uploads SET state='discarding',touched=? WHERE conversation=? AND state<>'discarding'",
        [now(), group],
    )?;
    for sql in [
        "UPDATE conversations SET owner_id=NULL,invite_token=NULL,pinned_message_id=NULL WHERE id=?",
        "DELETE FROM conversation_members WHERE conversation_id=?",
        "DELETE FROM group_join_requests WHERE conversation_id=?",
        "DELETE FROM group_member_mutes WHERE conversation_id=?",
        "DELETE FROM group_mutes WHERE conversation_id=?",
        "DELETE FROM messages WHERE conversation_id=?",
        "DELETE FROM conversations WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM attachment_uploads WHERE conversation=?1)",
    ] {
        db.execute(sql, [group])?;
    }
    Ok(())
}
