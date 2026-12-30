use super::{audience, parse};
use crate::{Context, Error, RpcResult, View, session::event};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, hash_map::Entry};

const FORBIDDEN: Error = Error::Rpc(-32009, "Group permission denied");
const MISSING: Error = Error::Rpc(-32007, "Poll unavailable");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    anonymous: bool,
    multiple: bool,
    correct: u8,
    explanation: String,
}

pub(super) struct Poll {
    pub(super) question: String,
    options: Vec<String>,
    settings: Settings,
}

impl Poll {
    pub(super) fn new(
        question: String,
        options: Vec<String>,
        settings: Option<Settings>,
    ) -> Result<Self, Error> {
        let valid =
            |s: &str, max| !s.contains('\0') && !s.trim().is_empty() && s.chars().count() <= max;
        let settings = settings.unwrap_or(Settings {
            anonymous: true,
            multiple: false,
            correct: 0,
            explanation: String::new(),
        });
        let mut unique = HashSet::new();
        if !valid(&question, 256)
            || !(2..=10).contains(&options.len())
            || options.iter().any(|s| !valid(s, 80) || !unique.insert(s))
            || usize::from(settings.correct) > options.len()
            || (settings.correct != 0 && settings.multiple)
            || (!settings.explanation.is_empty()
                && (settings.correct == 0 || !valid(&settings.explanation, 200)))
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            question,
            options,
            settings,
        })
    }

    pub(super) fn save(self, db: &Connection, id: i64) -> Result<(), Error> {
        let s = self.settings;
        db.execute(
            "INSERT INTO polls(message,anonymous,multiple,correct,explanation) VALUES(?,?,?,?,?)",
            params![id, s.anonymous, s.multiple, s.correct, s.explanation],
        )?;
        let mut insert =
            db.prepare_cached("INSERT INTO poll_options(message,position,label) VALUES(?,?,?)")?;
        for (index, label) in self.options.iter().enumerate() {
            insert.execute(params![id, index as i64 + 1, label])?;
        }
        Ok(())
    }
}

fn voter(row: &Row<'_>) -> rusqlite::Result<Value> {
    Ok(
        json!({"id":row.get::<_,i64>(0)?,"username":row.get::<_,String>(1)?,"nickname":row.get::<_,String>(2)?,
        "avatar":{"revision":row.get::<_,i64>(3)?,"present":row.get::<_,bool>(4)?}}),
    )
}

const VOTERS: &str = "SELECT u.id,u.username,u.nickname,u.avatar_revision,a.user_id IS NOT NULL
    FROM poll_votes v JOIN users u ON u.id=v.user LEFT JOIN user_avatars a ON a.user_id=u.id
    WHERE v.message=?";

struct Ballot {
    revision: i64,
    closed: bool,
    settings: Settings,
    options: Vec<String>,
    choices: HashMap<i64, i64>,
}

impl Ballot {
    fn load(db: &Connection, id: i64) -> Result<Self, Error> {
        let (revision, closed, settings) = db
            .prepare_cached("SELECT revision,closed,anonymous,multiple,correct,explanation FROM polls WHERE message=?")?
            .query_row([id], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    Settings {
                        anonymous: r.get(2)?,
                        multiple: r.get(3)?,
                        correct: r.get(4)?,
                        explanation: r.get(5)?,
                    },
                ))
            })
            .optional()?
            .ok_or(MISSING)?;
        let options = db
            .prepare_cached("SELECT label FROM poll_options WHERE message=? ORDER BY position")?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let choices = db
            .prepare_cached("SELECT user,choices FROM poll_votes WHERE message=?")?
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            revision,
            closed,
            settings,
            options,
            choices,
        })
    }

    fn selection(&self, user: i64) -> i64 {
        self.choices.get(&user).copied().unwrap_or(0)
    }

    fn project(&self, db: &Connection, id: i64, user: i64) -> RpcResult {
        let selection = self.selection(user);
        let reveal = self.closed || selection != 0;
        let s = &self.settings;
        let recent = if reveal && !s.anonymous && !self.choices.is_empty() {
            db.prepare_cached(&format!(
                "{VOTERS} ORDER BY v.voted_revision DESC,u.id LIMIT 3"
            ))?
            .query_map([id], voter)?
            .collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            Vec::new()
        };
        let options = self
            .options
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let votes = if reveal {
                    self.choices
                        .values()
                        .filter(|&&mask| mask & (1 << index) != 0)
                        .count()
                } else {
                    0
                };
                json!({"position":index+1,"label":label,"votes":votes})
            })
            .collect::<Vec<_>>();
        Ok(
            json!({"revision":self.revision,"closed":self.closed,"options":options,"anonymous":s.anonymous,"multiple":s.multiple,
            "quiz":s.correct!=0,"participants":self.choices.len(),"correct":if reveal {s.correct}else{0},
            "explanation":if reveal {s.explanation.as_str()}else{""},"recent":recent,"selection":selection}),
        )
    }

    fn voters(&self, ctx: &View<'_>, id: i64, choice: usize, after: i64) -> RpcResult {
        if self.settings.anonymous || (!self.closed && self.selection(ctx.user) == 0) {
            return Err(FORBIDDEN);
        }
        if !(1..=self.options.len()).contains(&choice) {
            return Err(Error::Invalid);
        }
        let limit = if after == 0 { 15usize } else { 50 };
        let mut members = ctx
            .db
            .prepare_cached(&format!(
                "{VOTERS} AND (v.choices & ?)<>0 AND v.user>? ORDER BY v.user LIMIT ?"
            ))?
            .query_map(
                params![id, 1i64 << (choice - 1), after, limit as i64 + 1],
                voter,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let next = if members.len() > limit {
            members.truncate(limit);
            members[limit - 1]["id"].clone()
        } else {
            json!(0)
        };
        Ok(json!({"members":members,"next":next}))
    }

    fn vote(&mut self, ctx: &mut Context<'_>, id: i64, choices: i64) -> Result<bool, Error> {
        if self.closed {
            return Err(Error::Rpc(-32009, "Poll closed"));
        }
        if choices >= (1 << self.options.len())
            || (!self.settings.multiple && choices.count_ones() > 1)
        {
            return Err(Error::Invalid);
        }
        let previous = self.selection(ctx.user);
        if previous == choices {
            return Ok(false);
        }
        if self.settings.correct != 0 && previous != 0 {
            return Err(FORBIDDEN);
        }
        if choices == 0 {
            ctx.db.execute(
                "DELETE FROM poll_votes WHERE message=? AND user=?",
                [id, ctx.user],
            )?;
            self.choices.remove(&ctx.user);
        } else {
            ctx.db.execute(
                "INSERT INTO poll_votes(message,user,choices,voted_revision) VALUES(?,?,?,?)
                ON CONFLICT(message,user) DO UPDATE SET choices=excluded.choices,voted_revision=excluded.voted_revision",
                [id, ctx.user, choices, self.revision + 1],
            )?;
            self.choices.insert(ctx.user, choices);
        }
        Ok(true)
    }
}

pub(super) fn summary(db: &Connection, id: i64, user: i64) -> RpcResult {
    Ballot::load(db, id)?.project(db, id, user)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    conversation: i64,
    message: i64,
    choice: Option<usize>,
    choices: Option<i64>,
    after: Option<i64>,
}

impl Query {
    fn parse(method: &str, p: &Value) -> Result<Self, Error> {
        let query: Self = parse(p)?;
        if query.message <= 0
            || query.conversation <= 0
            || query.choice.is_some() != (method == "get_poll_voters")
            || query.choices.is_some() != (method == "vote_poll")
            || query.choice == Some(0)
            || query.after.is_some_and(|v| v < 0 || query.choice.is_none())
            || query.choices.is_some_and(|v| v < 0)
        {
            return Err(Error::Invalid);
        }
        Ok(query)
    }
}

struct Opened {
    question: String,
    can_close: bool,
    ballot: Ballot,
}

impl Opened {
    fn load(ctx: &View<'_>, query: &Query) -> Result<Self, Error> {
        let (question, can_close) = ctx
            .db
            .prepare_cached(
                "SELECT m.body,m.sender_id=?1 OR c.owner_id=?1 OR own.is_admin
        FROM readable_messages m JOIN conversations c ON c.id=m.conversation_id
        JOIN conversation_members own ON own.conversation_id=c.id AND own.user_id=?1
        WHERE c.id=?2 AND m.id=?3 AND NOT m.deleted AND m.id>own.visible_after AND m.content='poll'",
            )?
            .query_row([ctx.user, query.conversation, query.message], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?
            .ok_or(MISSING)?;
        Ok(Self {
            question,
            can_close,
            ballot: Ballot::load(ctx.db, query.message)?,
        })
    }

    fn reply(self, ctx: &View<'_>, id: i64) -> RpcResult {
        Ok(
            json!({"summary":self.ballot.project(ctx.db,id,ctx.user)?,"can_close":self.can_close,"question":self.question}),
        )
    }
}

pub(super) fn read(ctx: &View<'_>, method: &str, p: &Value) -> RpcResult {
    let query = Query::parse(method, p)?;
    let poll = Opened::load(ctx, &query)?;
    match query.choice {
        Some(choice) => poll
            .ballot
            .voters(ctx, query.message, choice, query.after.unwrap_or(0)),
        None => poll.reply(ctx, query.message),
    }
}

pub(super) fn change(ctx: &mut Context<'_>, method: &str, p: &Value) -> RpcResult {
    let query = Query::parse(method, p)?;
    let mut poll = Opened::load(ctx, &query)?;
    let id = query.message;
    let revision = |db: &Connection| {
        db.query_row("SELECT revision FROM messages WHERE id=?", [id], |r| {
            r.get::<_, i64>(0)
        })
    };
    let ballot = &mut poll.ballot;
    let changed = if let Some(mask) = query.choices {
        ballot.vote(ctx, id, mask)?
    } else {
        if !poll.can_close {
            return Err(FORBIDDEN);
        }
        !std::mem::replace(&mut ballot.closed, true)
    };
    if changed {
        ballot.revision += 1;
        ctx.db.execute(
            "UPDATE polls SET revision=?,closed=? WHERE message=?",
            params![ballot.revision, ballot.closed, id],
        )?;
        let revision = revision(ctx.db)?;
        // 投票详情只随接收者自己的选择变化。
        let mut frames = HashMap::new();
        for (user, _) in audience(ctx, query.conversation, id)? {
            let text = match frames.entry(ballot.selection(user)) {
                Entry::Occupied(known) => known.into_mut(),
                Entry::Vacant(new) => {
                    let summary = ballot.project(ctx.db, id, user)?;
                    new.insert(event(
                        "poll_updated",
                        json!({"conversation":query.conversation,"message":id,"revision":revision,"summary":summary}),
                    ))
                }
            };
            ctx.send(user, false, text.clone());
        }
    }
    let mut reply = poll.reply(ctx, id)?;
    reply["revision"] = revision(ctx.db)?.into();
    Ok(reply)
}
