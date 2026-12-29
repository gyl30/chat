mod access;
pub(crate) mod channels;
mod groups;
mod personal;

use crate::{Context, Error, RpcResult, View, now};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) use access::InviteAttempts;
pub(crate) use groups::{erase_and_notify, manager, remove_membership, transfer_ownership};

const UNAVAILABLE: Error = Error::Rpc(-32006, "Conversation unavailable");
const GROUP_MISSING: Error = Error::Rpc(-32006, "Group unavailable");
const DENIED: Error = Error::Rpc(-32009, "Group permission denied");
const DELETED: Error = Error::Rpc(-32022, "Account deleted");

#[derive(Deserialize)]
#[serde(try_from = "i64")]
struct Id(i64);

impl TryFrom<i64> for Id {
    type Error = &'static str;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        (value > 0)
            .then_some(Self(value))
            .ok_or("expected a positive id")
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    id: Id,
    activity: Id,
    pinned: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Query {
    Conversations {
        before: Option<Cursor>,
        include_hidden: Option<bool>,
    },
    Members {
        conversation: Id,
    },
    GroupInvite {
        conversation: Id,
    },
    GroupJoinRequests {
        conversation: Id,
        before: Option<Id>,
    },
    Drafts {},
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    OpenDirectConversation {
        user: Id,
        #[serde(default)]
        title: String,
        #[serde(default)]
        members: Vec<i64>,
    },
    CreateGroup {
        title: String,
        members: Vec<Id>,
        #[serde(default)]
        user: i64,
    },
    SetTyping {
        conversation: Id,
        typing: bool,
    },
    JoinGroup {
        token: String,
    },
    CreateGroupInvite {
        conversation: Id,
    },
    RevokeGroupInvite {
        conversation: Id,
    },
    SetGroupJoinApproval {
        conversation: Id,
        required: bool,
    },
    RespondGroupJoinRequest {
        conversation: Id,
        user: Id,
        accept: bool,
    },
    RenameGroup {
        conversation: Id,
        title: String,
    },
    SetGroupDescription {
        conversation: Id,
        text: String,
    },
    SetGroupAnnouncement {
        conversation: Id,
        text: String,
    },
    PinGroupMessage {
        conversation: Id,
        message: Id,
    },
    UnpinGroupMessage {
        conversation: Id,
    },
    SetGroupMute {
        conversation: Id,
        muted: bool,
    },
    SetGroupMemberMute {
        conversation: Id,
        user: Id,
        seconds: i64,
    },
    SetGroupAdmin {
        conversation: Id,
        user: Id,
        admin: bool,
    },
    TransferGroupOwner {
        conversation: Id,
        user: Id,
    },
    RemoveGroupMember {
        conversation: Id,
        user: Id,
    },
    LeaveGroup {
        conversation: Id,
    },
    InviteGroupMembers {
        conversation: Id,
        members: Vec<Id>,
    },
    DissolveGroup {
        conversation: Id,
    },
    MarkRead {
        conversation: Id,
        message: Id,
    },
    MarkConversationsRead {
        conversation: Option<Id>,
        folder: Option<i64>,
    },
    SetDraft(personal::Draft),
    CreateConversationFolder {
        name: String,
    },
    RenameConversationFolder {
        folder: Id,
        name: String,
    },
    DeleteConversationFolder {
        folder: Id,
    },
    ReorderConversationFolder {
        folder: Id,
        up: bool,
    },
    MoveConversationToFolder {
        conversation: Id,
        folder: i64,
    },
    SetNotificationLevel {
        conversation: Id,
        level: i64,
        until: Option<i64>,
    },
    SetUnreadMark {
        conversation: Id,
        marked: bool,
    },
    SetConversationPinned {
        conversation: Id,
        pinned: bool,
    },
    HideConversation {
        conversation: Id,
        through: Option<i64>,
    },
    ClearHistory {
        conversation: Id,
        through: i64,
    },
}

pub(crate) fn read(ctx: &View<'_>, method: &str, p: &Value) -> RpcResult {
    use Query::*;
    if !p.is_object() {
        return Err(Error::Invalid);
    }
    let subject = method.strip_prefix("get_").ok_or(Error::NotFound)?;
    match serde_json::from_value(json!({(subject):p}))? {
        Conversations {
            before,
            include_hidden,
        } if !p["before"].is_array() => list(ctx, before, include_hidden.unwrap_or(false)),
        Members {
            conversation: Id(c),
        } => members(ctx, c),
        GroupInvite {
            conversation: Id(c),
        } => access::invite(ctx, c),
        GroupJoinRequests {
            conversation: Id(c),
            before,
        } => access::requests(ctx, c, before.map(|x| x.0)),
        Drafts {} => personal::drafts(ctx),
        _ => Err(Error::Invalid),
    }
}

pub(crate) fn handle(ctx: &mut Context<'_>, method: &str, p: &Value) -> RpcResult {
    use Command::*;
    use groups::Change;
    use personal::{Folder, Preference};
    if !p.is_object() {
        return Err(Error::Invalid);
    }
    let command: Command = serde_json::from_value(json!({(method):p}))?;
    match command {
        OpenDirectConversation {
            user: Id(peer),
            title,
            members,
        } if title.is_empty() && members.is_empty() => open_direct(ctx, peer),
        CreateGroup {
            title,
            members,
            user: 0,
        } if valid_title(&title) => groups::create(ctx, title, invitees(ctx.user, members)?),
        SetTyping {
            conversation: Id(c),
            typing,
        } => typing_event(ctx, c, typing),
        JoinGroup { token } => access::join(ctx, &token),
        CreateGroupInvite {
            conversation: Id(c),
        } => access::create_invite(ctx, c),
        RevokeGroupInvite {
            conversation: Id(c),
        } => access::revoke_invite(ctx, c),
        SetGroupJoinApproval {
            conversation: Id(c),
            required,
        } => groups::change(ctx, c, Change::Approval(required)),
        RespondGroupJoinRequest {
            conversation: Id(c),
            user: Id(user),
            accept,
        } => access::respond(ctx, c, user, accept),
        RenameGroup {
            conversation: Id(c),
            title,
        } if valid_title(&title) => groups::change(ctx, c, Change::Title(title)),
        SetGroupDescription {
            conversation: Id(c),
            text,
        } => groups::change(ctx, c, Change::Description(notice(text, 256)?)),
        SetGroupAnnouncement {
            conversation: Id(c),
            text,
        } => groups::change(ctx, c, Change::Announcement(notice(text, 4096)?)),
        PinGroupMessage {
            conversation: Id(c),
            message: Id(m),
        } => groups::change(ctx, c, Change::Pin(Some(m))),
        UnpinGroupMessage {
            conversation: Id(c),
        } => groups::change(ctx, c, Change::Pin(None)),
        SetGroupMute {
            conversation: Id(c),
            muted,
        } => groups::change(ctx, c, Change::Mute(muted)),
        SetGroupMemberMute {
            conversation: Id(c),
            user: Id(u),
            seconds,
        } if (-1..=31_536_000).contains(&seconds) => {
            groups::change(ctx, c, Change::MemberMute(u, seconds))
        }
        SetGroupAdmin {
            conversation: Id(c),
            user: Id(u),
            admin,
        } => groups::change(ctx, c, Change::Admin(u, admin)),
        TransferGroupOwner {
            conversation: Id(c),
            user: Id(u),
        } => groups::change(ctx, c, Change::Transfer(u)),
        RemoveGroupMember {
            conversation: Id(c),
            user: Id(u),
        } => groups::change(ctx, c, Change::Remove(u)),
        LeaveGroup {
            conversation: Id(c),
        } => groups::change(ctx, c, Change::Leave),
        InviteGroupMembers {
            conversation: Id(c),
            members,
        } => groups::change(ctx, c, Change::Invite(invitees(ctx.user, members)?)),
        DissolveGroup {
            conversation: Id(c),
        } => groups::dissolve(ctx, c),
        MarkRead {
            conversation: Id(c),
            message: Id(m),
        } => personal::read(ctx, c, m),
        MarkConversationsRead {
            conversation,
            folder,
        } => personal::bulk_read(ctx, conversation.map(|x| x.0), folder),
        SetDraft(draft) => personal::save(ctx, draft),
        CreateConversationFolder { name } => personal::folder(ctx, Folder::Create(name)),
        RenameConversationFolder {
            folder: Id(f),
            name,
        } => personal::folder(ctx, Folder::Rename(f, name)),
        DeleteConversationFolder { folder: Id(f) } => personal::folder(ctx, Folder::Delete(f)),
        ReorderConversationFolder { folder: Id(f), up } => {
            personal::folder(ctx, Folder::Reorder(f, up))
        }
        MoveConversationToFolder {
            conversation: Id(c),
            folder,
        } if folder >= 0 => personal::folder(ctx, Folder::Move(c, folder)),
        SetNotificationLevel {
            conversation: Id(c),
            level,
            until,
        } => personal::update(ctx, c, Preference::Notification(level, until.unwrap_or(0))),
        SetUnreadMark {
            conversation: Id(c),
            marked,
        } => personal::update(ctx, c, Preference::Mark(marked)),
        SetConversationPinned {
            conversation: Id(c),
            pinned,
        } => personal::update(ctx, c, Preference::Pin(pinned)),
        HideConversation {
            conversation: Id(c),
            through: None,
        } => personal::update(ctx, c, Preference::Hide),
        ClearHistory {
            conversation: Id(c),
            through,
        } if through >= 0 => personal::update(ctx, c, Preference::Clear(through)),
        _ => Err(Error::Invalid),
    }
}

fn list(ctx: &View<'_>, before: Option<Cursor>, include_hidden: bool) -> RpcResult {
    let (pinned, activity, id) = before.map_or((2, i64::MAX, i64::MAX), |c| {
        (i64::from(c.pinned), c.activity.0, c.id.0)
    });
    let page: String = ctx
        .db
        .prepare_cached(include_str!("../../../common/sql/conversations.sql"))?
        .query_row(
            params![ctx.user, pinned, activity, id, include_hidden],
            |r| r.get(0),
        )?;
    serde_json::from_str(&page).map_err(|_| Error::Server)
}

fn open_direct(ctx: &mut Context<'_>, peer: i64) -> RpcResult {
    let db = ctx.db;
    let user = ctx.user;
    if db
        .prepare_cached("SELECT 1 FROM users WHERE id=? AND deleted_at IS NOT NULL")?
        .exists([peer])?
    {
        return Err(DELETED);
    }
    if !db
        .prepare_cached("SELECT 1 FROM contacts WHERE owner_id=? AND contact_id=?")?
        .exists([user, peer])?
    {
        return Err(Error::Rpc(-32005, "Contact required"));
    }
    let (low, high) = (user.min(peer), user.max(peer));
    db.execute(
        "INSERT INTO conversations(kind,direct_user_low,direct_user_high,activity)
        VALUES('direct',?1,?2,?3) ON CONFLICT DO NOTHING",
        [low, high, now()],
    )?;
    let id: i64 = db.query_row(
        "SELECT id FROM conversations WHERE kind='direct'
        AND direct_user_low=? AND direct_user_high=?",
        [low, high],
        |row| row.get(0),
    )?;
    db.execute(
        "INSERT INTO conversation_members(conversation_id,user_id)
        VALUES(?1,?2),(?1,?3) ON CONFLICT DO NOTHING",
        [id, user, peer],
    )?;
    Ok(json!({"conversation":id}))
}

fn members(ctx: &View<'_>, c: i64) -> RpcResult {
    let mut stmt = ctx.db.prepare_cached(
        "SELECT u.id,u.username,u.id IS c.owner_id,m.is_admin,u.avatar_revision,a.user_id IS NOT NULL,
             coalesce(p.until,0),u.nickname,coalesce(ct.remark,''),m.joined_message_id
         FROM conversation_members own
         JOIN conversations c ON c.id=own.conversation_id
         JOIN conversation_members m ON m.conversation_id=c.id
         JOIN users u ON u.id=m.user_id
         LEFT JOIN contacts ct ON ct.owner_id=?2 AND ct.contact_id=u.id
         LEFT JOIN user_avatars a ON a.user_id=u.id
         LEFT JOIN group_member_mutes p ON p.conversation_id=c.id AND p.user_id=u.id
         WHERE own.conversation_id=?1 AND own.user_id=?2
           AND (c.kind<>'channel' OR m.user_id=c.owner_id) ORDER BY u.id",
    )?;
    let members = stmt
        .query_map([c, ctx.user], |r| {
            let role = if r.get::<_, bool>(2)? {
                "owner"
            } else if r.get::<_, bool>(3)? {
                "admin"
            } else {
                "member"
            };
            Ok(
                json!({"id":r.get::<_,i64>(0)?,"username":r.get::<_,String>(1)?,"role":role,
        "avatar_revision":r.get::<_,i64>(4)?,"has_avatar":r.get::<_,bool>(5)?,
        "speech_until":r.get::<_,i64>(6)?,"nickname":r.get::<_,String>(7)?,
        "remark":r.get::<_,String>(8)?,"joined_message_id":r.get::<_,i64>(9)?}),
            )
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if members.is_empty() {
        return Err(UNAVAILABLE);
    }
    Ok(json!({"members":members}))
}

fn check_blocks(db: &Connection, actor: i64, peers: &[i64]) -> Result<(), Error> {
    let mut blocked = false;
    let mut stmt = db.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM user_blocks WHERE owner_id=?1 AND blocked_id=?2),
          EXISTS(SELECT 1 FROM user_blocks WHERE owner_id=?2 AND blocked_id=?1)",
    )?;
    for &peer in peers {
        let (by_me, by_peer): (bool, bool) =
            stmt.query_row([actor, peer], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if by_me {
            return Err(Error::Rpc(-32021, "Peer blocked"));
        }
        blocked |= by_peer;
    }
    if blocked {
        return Err(Error::Rpc(-32020, "Blocked by peer"));
    }
    Ok(())
}

pub(crate) fn can_send(ctx: &View<'_>, conversation: i64) -> Result<(), Error> {
    let (muted, peer, deleted): (bool, Option<i64>, bool) = ctx
        .db
        .prepare_cached(
            "SELECT coalesce(c.kind='group' AND own.is_admin=0 AND own.user_id<>c.owner_id
              AND (g.conversation_id IS NOT NULL OR p.until=-1 OR p.until>?3),0),
              peer.id,peer.deleted_at IS NOT NULL
         FROM conversations c JOIN conversation_members own ON c.id=own.conversation_id AND own.user_id=?1
         LEFT JOIN users peer ON c.kind='direct'
            AND peer.id=CASE WHEN c.direct_user_low=?1 THEN c.direct_user_high ELSE c.direct_user_low END
         LEFT JOIN group_mutes g ON g.conversation_id=c.id
         LEFT JOIN group_member_mutes p ON p.conversation_id=c.id AND p.user_id=?1
         WHERE c.id=?2 AND (c.kind='group' OR (c.kind='channel' AND c.owner_id=?1) OR peer.deleted_at IS NOT NULL OR EXISTS(
             SELECT 1 FROM contacts WHERE owner_id=?1 AND contact_id=peer.id))",
        )?
        .query_row([ctx.user, conversation, now()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?
        .ok_or(UNAVAILABLE)?;
    if deleted {
        return Err(DELETED);
    }
    if muted {
        return Err(Error::Rpc(-32015, "Group speech is muted"));
    }
    if let Some(peer) = peer {
        check_blocks(ctx.db, ctx.user, &[peer])?;
    }
    Ok(())
}

fn typing_event(ctx: &mut Context<'_>, c: i64, typing: bool) -> RpcResult {
    can_send(ctx, c).map_err(|error| match error {
        Error::Rpc(..) => Error::Rpc(-32006, "Communication not allowed"),
        _ => error,
    })?;
    let event = json!({"conversation":c,"user":ctx.user,"username":ctx.username,"typing":typing});
    let mut realtime = false;
    for member in ctx.members(c)? {
        if member != ctx.user && ctx.online(member) {
            ctx.notify(member, "typing", event.clone());
            realtime = true;
        }
    }
    Ok(json!({"realtime":realtime}))
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.contains('\0') && !name.contains(chat_protocol::directional)
}

fn valid_title(title: &str) -> bool {
    title.len() <= 256 && valid_name(title)
}

fn notice(mut text: String, limit: usize) -> Result<String, Error> {
    if text.len() > 4096 || text.chars().count() > limit || text.contains('\0') {
        return Err(Error::Invalid);
    }
    if text.trim().is_empty() {
        text.clear();
    }
    Ok(text)
}

fn invitees(actor: i64, people: Vec<Id>) -> Result<Vec<i64>, Error> {
    let mut members: Vec<_> = people.into_iter().map(|id| id.0).collect();
    members.sort_unstable();
    if members.is_empty()
        || members.contains(&actor)
        || members.windows(2).any(|pair| pair[0] == pair[1])
    {
        return Err(Error::Invalid);
    }
    Ok(members)
}

#[cfg(test)]
mod tests;
