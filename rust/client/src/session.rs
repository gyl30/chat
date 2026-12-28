mod outbox;
#[cfg(test)]
mod tests;

use crate::{
    Command, Draft, Event, Login, OutboxState, Upload,
    store::{RoomRejection, Store},
    wire::{self, Error, Wire},
};
use serde_json::{Value, json};
use tokio::{
    sync::mpsc::{Receiver, Sender},
    time::{self, Duration},
};

type Result<T> = std::result::Result<T, Error>;

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::Rejected("本地数据读写失败，请检查磁盘与文件权限".into())
    }
}

struct Session<'a> {
    store: Store,
    sending: outbox::Sending,
    commands: Receiver<Command>,
    events: &'a Sender<Event>,
}

pub async fn run(
    login: Login,
    commands: Receiver<Command>,
    events: &Sender<Event>,
) -> std::result::Result<(), String> {
    let store = Store::open(&login.server, &login.username)?;
    let mut session = Session {
        store,
        sending: Default::default(),
        commands,
        events,
    };
    match session.run(login).await {
        Ok(()) => Ok(()),
        Err(Error::Revoked) => {
            session.store.forget(false).map_err(|e| e.to_string())?;
            Err(Error::Revoked.reason())
        }
        Err(e) => Err(e.reason()),
    }
}

impl Session<'_> {
    async fn emit(&self, event: Event) -> Result<()> {
        self.events
            .send(event)
            .await
            .map_err(|_| Error::Disconnected)
    }

    async fn dispatch(
        &self,
        wire: &mut Wire,
        frame: tokio_tungstenite::tungstenite::Message,
    ) -> Result<()> {
        if let Some((method, params)) = wire.dispatch(frame).await? {
            if method == "conversation"
                && params["removed"] == true
                && let Some(room) = params["conversation"].as_i64().filter(|id| *id > 0)
                && self
                    .store
                    .reject_room(room, "会话不可用", RoomRejection::Removed)?
            {
                self.outbox().await?;
            }
            self.emit(Event::Notification(method, params)).await?;
        }
        Ok(())
    }

    async fn call(&self, wire: &mut Wire, method: &str, params: &Value) -> Result<Value> {
        let id = wire.start(method, params).await?;
        loop {
            let frame = wire.read().await?;
            self.dispatch(wire, frame).await?;
            if let Some(reply) = wire.take_reply(id) {
                return reply.result;
            }
        }
    }

    async fn authenticate(&mut self, wire: &mut Wire, login: &mut Login) -> Result<i64> {
        let (secret, token) = self.store.credentials()?;
        let response = if login.password.is_empty() {
            let token =
                token.ok_or_else(|| Error::Rejected("未保存登录凭证，请输入密码".into()))?;
            self.call(
                wire,
                "resume_session",
                &json!({"token":token,"device_secret":secret}),
            )
            .await?
        } else {
            if login.register {
                self.call(
                    wire,
                    "register",
                    &json!({"username":login.username,"password":login.password}),
                )
                .await?;
            }
            let password = std::mem::take(&mut login.password);
            self.call(wire, "authenticate",&json!({"username":login.username,"password":password,
                "device_secret":secret,"device_name":std::env::consts::OS,"client_type":"Rust Desktop"})).await?
        };
        if response["authenticated"] != true {
            return Err(Error::Rejected("用户名或密码错误".into()));
        }
        let id = response["user"]
            .as_i64()
            .filter(|id| *id > 0)
            .ok_or(Error::Disconnected)?;
        self.store
            .login(id, response["token"].as_str().filter(|s| !s.is_empty()))?;
        Ok(id)
    }

    async fn run(&mut self, mut login: Login) -> Result<()> {
        let mut socket = Wire::open(&login.server).await?;
        let user = self.authenticate(&mut socket, &mut login).await?;
        loop {
            self.emit(Event::Online(user)).await?;
            match self.online(&mut socket, user).await {
                Err(Error::Disconnected) => {}
                result => return result,
            }
            drop(socket);
            self.sending = Default::default();
            self.outbox().await?;
            self.emit(Event::Offline).await?;
            let mut delay = 1;
            loop {
                let wait = time::sleep(Duration::from_secs(delay));
                tokio::pin!(wait);
                loop {
                    tokio::select! {
                        _=&mut wait=>break,
                        cmd=self.commands.recv()=>match cmd {
                            None=>return Ok(()),
                            Some(Command::Logout)=>{
                                self.store.forget(false)?;
                                return Err(Error::Rejected("本机已退出，服务器未确认撤销登录".into()))
                            }
                            Some(Command::Retry(_))=>{
                                self.emit(Event::Error("网络断开，恢复连接后再试".into())).await?;
                            }
                            Some(cmd)=>self.local(cmd,None).await?,
                        }
                    }
                }
                delay = (delay * 2).min(30);
                if let Ok(mut next) = Wire::open(&login.server).await {
                    match self.authenticate(&mut next, &mut login).await {
                        Ok(id) if id == user => {
                            socket = next;
                            break;
                        }
                        Err(Error::Disconnected) => continue,
                        Err(e) => return Err(e),
                        Ok(_) => return Err(Error::Revoked),
                    }
                }
            }
        }
    }

    async fn outbox(&self) -> Result<()> {
        let mut pending = self.store.pending()?;
        for item in &mut pending {
            if self.sending.contains(item.id) {
                item.state = OutboxState::Sending;
            }
        }
        self.emit(Event::Outbox(pending)).await
    }

    async fn local(&mut self, cmd: Command, wire: Option<&mut Wire>) -> Result<()> {
        match cmd {
            Command::Save(d) => {
                self.store.save(&d, true)?;
                return Ok(());
            }
            Command::Send(params, draft) => {
                if let Err(e) = outbox::enqueue(&mut self.store, params, draft.as_ref()) {
                    return self
                        .emit(match draft {
                            Some(d) => Event::QueueFailed(d, e.reason()),
                            None => Event::Error(e.reason()),
                        })
                        .await;
                }
                if let Some(d) = draft {
                    self.emit(Event::Queued(d)).await?
                }
            }
            Command::Upload(upload, ack) => {
                let result = self
                    .store
                    .track(&upload)
                    .map_err(|_| "保存上传任务失败".to_string());
                let _ = ack.send(result);
                return self.emit(Event::Uploads(self.store.uploads()?)).await;
            }
            Command::ForgetUpload(id) => {
                return self.forget_upload(id).await;
            }
            Command::Retry(id) | Command::Remove(id) => {
                let changed = match cmd {
                    Command::Retry(_) => self.store.retry(id)?,
                    _ => self.store.remove(id)?,
                };
                if !changed {
                    return self
                        .emit(Event::Error("待发送消息已更新，请重新打开发件箱".into()))
                        .await;
                }
            }
            Command::Request(_, _, reply) => {
                let _ = reply.send(Err("网络断开，恢复连接后再试".into()));
                return Ok(());
            }
            Command::Call("set_typing", _) => return Ok(()),
            Command::Call(method, _) => {
                return self
                    .emit(Event::CallFailed {
                        method,
                        reason: "网络断开，恢复连接后再试".into(),
                    })
                    .await;
            }
            Command::Logout => {
                return self
                    .emit(Event::Error("网络断开，恢复连接后再试".into()))
                    .await;
            }
        }
        if let Some(wire) = wire {
            self.sending.flush(&self.store, wire).await?;
        }
        self.outbox().await
    }

    async fn sync_drafts(&self, wire: &mut Wire) -> Result<()> {
        for params in self.store.drafts(true)? {
            match self.call(wire, "set_draft", &params).await {
                Ok(result) => {
                    if let Ok(draft) = serde_json::from_value::<Draft>(result)
                        && params["conversation"] == draft.conversation
                        && let Some(submitted) = params["edited"].as_i64()
                    {
                        if draft.edited < submitted {
                            if self.store.adjust_draft(submitted, &draft)? {
                                self.emit(Event::DraftAdjusted { submitted, draft }).await?;
                            }
                        } else {
                            self.store.save(&draft, false)?;
                            self.emit(Event::Draft(draft)).await?;
                        }
                    }
                }
                Err(Error::Rejected(_)) => {
                    if let Ok(d) = serde_json::from_value(params) {
                        self.store.save(&d, false)?;
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    async fn forget_upload(&self, id: i64) -> Result<()> {
        self.store.forget_upload(id)?;
        self.emit(Event::Uploads(self.store.uploads()?)).await
    }

    async fn check_receipt(&self, wire: &mut Wire, user: i64, job: &Upload) -> Result<()> {
        match self
            .call(wire, "query_attachment", &json!({"upload":job.id}))
            .await
        {
            Ok(status) => {
                let receipt = &status["message"];
                if receipt["from"] == user && job.matches_receipt(receipt) {
                    self.forget_upload(job.id).await?;
                }
            }
            // 任务可能已过期。没有发布回执时保留本地记录，供用户重传或移除。
            Err(Error::Rejected(_) | Error::MissingUpload) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    // 注销、取消上传和草稿同步必须在会话内完成，即便发起请求的窗口已经关闭。
    async fn remote_call(
        &mut self,
        wire: &mut Wire,
        method: &'static str,
        params: &Value,
    ) -> Result<Option<Value>> {
        let result = self.call(wire, method, params).await;
        if method == "cancel_attachment" {
            let id = params["upload"]
                .as_i64()
                .filter(|&id| id > 0)
                .ok_or_else(|| Error::Rejected("上传任务无效".into()))?;
            let value = match result {
                Ok(value) if value["cancelled"] == true => value,
                Err(Error::MissingUpload) => json!({"cancelled":false}),
                Ok(_) => return Err(Error::Rejected("服务器未确认取消上传".into())),
                Err(error) => return Err(error),
            };
            self.forget_upload(id).await?;
            return Ok(Some(value));
        }
        let result = match result {
            Err(e @ Error::MissingUpload) => return Err(Error::Rejected(e.reason())),
            value => value?,
        };
        if method == "delete_account" && result["deleted"] == true {
            self.store.forget(true)?;
            self.emit(Event::LoggedOut("已注销账号".into())).await?;
            return Ok(None);
        }
        if method == "get_drafts"
            && let Some(drafts) = result["drafts"].as_array()
        {
            for draft in drafts {
                if let Ok(d) = serde_json::from_value::<Draft>(draft.clone()) {
                    self.store.save(&d, false)?;
                    self.emit(Event::Draft(d)).await?;
                }
            }
        }
        Ok(Some(result))
    }

    async fn handle(&mut self, wire: &mut Wire, cmd: Command) -> Result<bool> {
        match cmd {
            Command::Logout => {
                self.store.forget(false)?;
                let status = match self.call(wire, "logout_session", &json!({})).await {
                    Ok(_) | Err(Error::Revoked) => "已退出登录",
                    _ => "本机已退出，服务器未确认撤销登录",
                };
                self.emit(Event::LoggedOut(status.into())).await?;
                return Ok(false);
            }
            Command::Request(method, params, reply) if !reply.is_closed() => {
                let result = match self.remote_call(wire, method, &params).await {
                    Ok(Some(value)) => Ok(value),
                    Ok(None) => return Ok(false),
                    Err(Error::Rejected(e)) => Err(e),
                    Err(e) => return Err(e),
                };
                let _ = reply.send(result);
            }
            Command::Request(..) => {}
            Command::Call(method, mut params) => {
                match self.remote_call(wire, method, &params).await {
                    Ok(None) => return Ok(false),
                    Ok(Some(result)) => {
                        if method == "change_password" {
                            params = Value::Null
                        }
                        self.emit(Event::Reply {
                            method,
                            params,
                            result,
                        })
                        .await?;
                    }
                    Err(Error::Rejected(reason)) => {
                        self.emit(Event::CallFailed { method, reason }).await?
                    }
                    Err(e) => return Err(e),
                }
            }
            cmd => match self.local(cmd, Some(wire)).await {
                Err(Error::Rejected(reason)) => self.emit(Event::Error(reason)).await?,
                result => result?,
            },
        }
        Ok(true)
    }

    async fn refresh_muted(&self, wire: &mut Wire) -> Result<()> {
        if !self.store.has_muted()? {
            return Ok(());
        }
        let scopes = match self.call(wire, "message_search_scopes", &json!({})).await {
            Ok(scopes) => scopes,
            Err(Error::Rejected(_)) => return Ok(()),
            Err(error) => return Err(error),
        };
        // 只有完整的成员列表才能证明用户在离线期间已经退群。
        if let Some(scopes) = scopes.as_array()
            && let Some(rooms) = scopes
                .iter()
                .map(|item| item["id"].as_i64().filter(|id| *id > 0))
                .collect::<Option<Vec<_>>>()
            && self.store.reconcile_muted(&rooms)?
        {
            self.outbox().await?;
        }
        Ok(())
    }

    async fn online(&mut self, wire: &mut Wire, user: i64) -> Result<()> {
        let mut interval = time::interval(Duration::from_millis(900));
        interval.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
        self.sending.flush(&self.store, wire).await?;
        self.outbox().await?;
        let uploads = self.store.uploads()?;
        let mut pending: Vec<_> = uploads
            .iter()
            .filter(|job| job.confirmed == job.size)
            .cloned()
            .collect();
        self.emit(Event::Uploads(uploads)).await?;
        for value in self.store.drafts(false)? {
            if let Ok(d) = serde_json::from_value(value) {
                self.emit(Event::Draft(d)).await?;
            }
        }
        self.refresh_muted(wire).await?;
        loop {
            if self.finish_sends(wire).await? {
                self.sending.flush(&self.store, wire).await?;
                self.outbox().await?;
            }
            tokio::select! {
                frame = wire.read() => self.dispatch(wire, frame?).await?,
                _ = interval.tick() => {
                    self.sync_drafts(wire).await?;
                    // 登录和重连不等待整批上传查询；每轮最多核对一条已完成分片的任务。
                    if let Some(job) = pending.pop() {
                        self.check_receipt(wire, user, &job).await?;
                    }
                },
                cmd = self.commands.recv() => {
                    let Some(cmd)=cmd else { return Ok(()) };
                    if let Command::Remove(id) | Command::Retry(id) = cmd
                        && self.sending.contains(id)
                    {
                        self.emit(Event::Error("消息正在发送，暂时无法操作".into())).await?;
                        continue;
                    }
                    if !self.handle(wire,cmd).await? {return Ok(())}
                }
            }
        }
    }
}
