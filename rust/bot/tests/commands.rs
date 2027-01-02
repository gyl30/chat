use axum::{
    Json, Router,
    body::Bytes,
    http::{HeaderMap, StatusCode, Uri},
};
use serde_json::{Value, json};
use std::{
    fs,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{io::AsyncWriteExt, net::TcpListener, process::Command, time::timeout};

#[cfg(unix)]
#[path = "commands/bridge.rs"]
mod bridge;
#[cfg(unix)]
#[path = "commands/cli.rs"]
mod cli;

struct Calls {
    messages: Arc<Mutex<Vec<Value>>>,
    url: String,
    conversations: Arc<Mutex<Vec<Option<String>>>>,
    log: Arc<Mutex<Vec<(String, String, String)>>>,
}

impl Calls {
    async fn start(messages: Vec<&'static str>, fail_once: bool) -> Self {
        Self::with_updates(
            messages
                .into_iter()
                .map(|text| json!({"text":text}))
                .collect(),
            fail_once,
        )
        .await
    }

    async fn with_updates(messages: Vec<Value>, fail_once: bool) -> Self {
        let conversations = Arc::new(Mutex::new(vec![]));
        let targets = conversations.clone();
        let log = Arc::new(Mutex::new(vec![]));
        let records = log.clone();
        let updates = Arc::new(Mutex::new(messages));
        let messages = updates.clone();
        let fail = Arc::new(std::sync::atomic::AtomicBool::new(fail_once));
        let router = Router::new().fallback(move |uri: Uri, headers: HeaderMap, body: Bytes| {
            let records = records.clone();
            let targets = targets.clone();
            let messages = messages.lock().unwrap().clone();
            let fail = fail.clone();
            async move {
                assert_eq!(headers["authorization"], "Bearer TEST_ONLY");
                targets.lock().unwrap().push(headers.get("x-chat-conversation").map(|h|h.to_str().unwrap().to_owned()));
                let key = headers
                    .get("idempotency-key")
                    .map(|h| h.to_str().unwrap())
                    .unwrap_or("");
                records.lock().unwrap().push((
                    uri.to_string(),
                    key.to_owned(),
                    String::from_utf8_lossy(&body).to_string(),
                ));
                let route = uri.path().strip_prefix("/api/v1/bot/").unwrap();
                let data = match route {
                    "getFile" => json!({"ok":true,"url":"https://example.invalid/object","size":1,"checksum":"abc"}),
                    "getMe" => json!({"ok":true,"bot":{"id":1,"conversation":2}}),
                    "getUpdates" => {
                        let offset = uri
                            .query()
                            .unwrap()
                            .strip_prefix("offset=")
                            .unwrap()
                            .split('&')
                            .next()
                            .unwrap()
                            .parse::<usize>()
                            .unwrap();
                        if offset==11 && let Some(path)=messages.get(1).and_then(|m|m["wait"].as_str()) {
                            while !std::path::Path::new(path).is_file() {
                                tokio::time::sleep(Duration::from_millis(10)).await;
                            }
                        }
                        if offset >= messages.len()+10 && messages.get(1).is_some_and(|m| m["wait"].is_string()) {
                            tokio::time::sleep(Duration::from_secs(1)).await;
                        }
                        let updates: Vec<_> = messages
                            .iter()
                            .enumerate()
                            .filter_map(|(i, t)| {
                                let id = 10 + i;
                                (id >= offset && (offset>0 || !t["wait"].is_string()))
                                    .then(|| {
                                        let mut message=t.clone();
                                        message["id"]=json!(id);
                                        json!({"update_id":id,"message":message})
                                    })
                            })
                            .collect();
                        json!({"ok":true,"updates":updates})
                    }
                    "sendMessage" | "sendPhoto" if fail.swap(false, std::sync::atomic::Ordering::SeqCst) => {
                        return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"ok":false})));
                    }
                    "sendMessage" | "sendPhoto" | "sendDocument" | "editMessage" => {
                        json!({"ok":true,"message_id":21,"conversation":2})
                    }
                    _ => panic!("unexpected request {route}"),
                };
                (StatusCode::OK, Json(data))
            }
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self {
            messages: updates,
            url,
            log,
            conversations,
        }
    }

    async fn run(&self, args: &[&str], input: &str, ok: bool) -> Vec<Value> {
        let mut child = Command::new(env!("CARGO_BIN_EXE_chat-bot"))
            .args(args)
            .env("CHAT_BOT_URL", &self.url)
            .env("CHAT_BOT_TOKEN", "TEST_ONLY")
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .await
            .unwrap();
        let output = timeout(Duration::from_secs(12), child.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(!stderr.contains("TEST_ONLY") && !stdout.contains("TEST_ONLY"));
        assert_eq!(output.status.success(), ok, "{stderr}");
        stdout
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

#[tokio::test]
async fn hook_sends_only_requested_summary_and_updates_progress() {
    let calls = Calls::start(vec![], false).await;
    let event =
        json!({"stage":"构建","summary":"**成功**","event_id":"build-21","unrelated":"PRIVATE"});
    let receipt = calls.run(&["hook"], &event.to_string(), true).await;
    assert_eq!(receipt[0]["message_id"], 21);
    let mut edited = event;
    edited["message_id"] = json!(21);
    calls.run(&["hook"], &edited.to_string(), true).await;
    calls.run(&["hook"],r#"{"hook_event_name":"Stop","session_id":"x","last_assistant_message":"完成","transcript_path":"PRIVATE"}"#,true).await;
    let records = calls.log.lock().unwrap();
    assert_eq!(records[0].1, "build-21");
    assert_eq!(
        serde_json::from_str::<Value>(&records[0].2).unwrap(),
        json!({"text":"**构建**\n\n**成功**","markdown":true})
    );
    assert!(records[1].0.ends_with("/editMessage"));
    assert!(records[2].2.contains("完成"));
    assert!(records.iter().all(|(_, _, text)| !text.contains("PRIVATE")));
}

#[tokio::test]
async fn mcp_lists_and_runs_tools_and_limits_file_access() {
    let calls = Calls::start(vec![], false).await;
    let directory = tempfile::tempdir().unwrap();
    let files = directory.path().join("attachments");
    fs::create_dir(&files).unwrap();
    fs::write(files.join("result.txt"), "GOOD").unwrap();
    fs::write(directory.path().join("private"), "PRIVATE").unwrap();
    let lines = r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":1,"method":"tools/list"}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"chat_send_message","arguments":{"text":"完成","key":"mcp-key"}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"chat_send_file","arguments":{"path":"../private"}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"chat_send_file","arguments":{"path":"result.txt"}}}
"#;
    let replies = calls
        .run(
            &["mcp", "--attachments-dir", files.to_str().unwrap()],
            lines,
            true,
        )
        .await;
    assert_eq!(replies.len(), 5);
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
    assert!(
        replies[1]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "chat_send_file")
    );
    assert!(
        replies[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("message_id")
    );
    assert_eq!(replies[3]["result"]["isError"], true);
    let denied = calls
        .run(&["mcp"], lines.lines().last().unwrap(), true)
        .await;
    assert_eq!(denied[0]["error"]["code"], -32602);
    let records = calls.log.lock().unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].1, "mcp-key");
    assert!(records[1].2.contains("GOOD") && !records[1].2.contains("PRIVATE"));
}

#[cfg(unix)]
#[tokio::test]
async fn bridge_retries_the_reply_without_rerunning_agents_and_resumes_local_threads() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let test_agent = dir.path().join("test-agent");
    fs::write(
        &test_agent,
        r#"#!/bin/sh
set -eu
[ -z "${CHAT_BOT_TOKEN:-}" ]
echo "$CHAT_SESSION:$CHAT_UPDATE_ID:$*" >> calls
if [ "$CHAT_SESSION" = demo ]; then cat; exit; fi
cat >/dev/null
echo '{"type":"thread.started","thread_id":"abcd-1234"}'
echo '{"type":"item.completed","item":{"type":"command_execution","text":"debug"}}'
echo '{"type":"item.completed","item":{"type":"agent_message","text":"完成"}}'
echo '{"type":"turn.completed"}'
"#,
    )
    .unwrap();
    fs::set_permissions(&test_agent, fs::Permissions::from_mode(0o700)).unwrap();
    let config = dir.path().join("bridge.json");
    fs::write(
        &config,
        json!({
            "state":dir.path().join("state.json"),"offset":0,"default":"demo",
            "sessions":{
                "demo":{"program":test_agent,"cwd":dir.path()},
                "code":{"adapter":"codex","program":test_agent,"cwd":dir.path()}
            }
        })
        .to_string(),
    )
    .unwrap();
    let calls = Calls::start(vec!["中文 $(echo text)", "@code 继续", "@code 复查"], true).await;
    let args = ["bridge", config.to_str().unwrap(), "--once"];
    calls.run(&args, "", false).await;
    calls.run(&args, "", true).await;
    calls.run(&args, "", true).await;
    let steps = fs::read_to_string(dir.path().join("calls")).unwrap();
    assert_eq!(steps.lines().count(), 3);
    assert!(
        steps.contains("demo:10:")
            && steps.contains("code:12:exec --sandbox read-only --json resume abcd-1234 -")
    );
    let records = calls.log.lock().unwrap();
    let sent: Vec<_> = records
        .iter()
        .filter(|(url, _, _)| url.ends_with("sendMessage"))
        .collect();
    assert_eq!(sent.len(), 4);
    assert_eq!(sent[0], sent[1]);
    assert_eq!(sent[0].1, "bridge-10");
    assert!(sent[0].2.contains("中文 $(echo text)"));
    assert!(sent[3].2.contains("完成") && !sent[3].2.contains("debug"));
    assert!(records.last().unwrap().0.contains("offset=13&"));
}

#[cfg(unix)]
#[tokio::test]
async fn bridge_skips_history_and_does_not_accept_another_bot_state() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("bridge.json");
    let state = dir.path().join("state.json");
    fs::write(
        &config,
        json!({
            "state":state, "default":"demo", "sessions":{"demo":{"program":"/bin/cat"}}
        })
        .to_string(),
    )
    .unwrap();
    let args = ["bridge", config.to_str().unwrap(), "--once"];
    let calls = Calls::start(vec!["旧指令"], false).await;
    calls.run(&args, "", true).await;
    let records = calls.log.lock().unwrap().clone();
    assert!(
        records
            .iter()
            .all(|(url, _, _)| !url.ends_with("sendMessage"))
    );
    assert!(records.last().unwrap().0.contains("offset=11&"));
    let different = Calls::start(vec!["其他服务"], false).await;
    different.run(&args, "", false).await;
    assert_eq!(different.log.lock().unwrap().len(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn bridge_does_not_execute_a_second_time_after_interruption() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("bridge.json");
    let state = dir.path().join("state.json");
    fs::write(&config, json!({
        "offset":0, "state":state, "default":"task",
        "sessions":{"task":{"program":"/bin/sh","cwd":dir.path(),"args":["-c","cat >/dev/null; echo started >> count; sleep 1; echo finished"]}}
    }).to_string()).unwrap();
    let calls = Calls::start(vec!["一次任务"], false).await;
    let args = ["bridge", config.to_str().unwrap(), "--once"];
    let mut child = Command::new(env!("CARGO_BIN_EXE_chat-bot"))
        .args(args)
        .env("CHAT_BOT_URL", &calls.url)
        .env("CHAT_BOT_TOKEN", "TEST_ONLY")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let count = dir.path().join("count");
    timeout(Duration::from_secs(5), async {
        while !count.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    child.kill().await.unwrap();
    calls.run(&args, "", true).await;
    assert_eq!(fs::read_to_string(count).unwrap(), "started\n");
    let records = calls.log.lock().unwrap();
    let sent = records
        .iter()
        .find(|(url, _, _)| url.ends_with("sendMessage"))
        .unwrap();
    assert!(sent.2.contains("结果未知"));
}

#[tokio::test]
async fn target_is_a_header_and_attachment_links_are_never_followed() {
    let calls = Calls::start(vec![], false).await;
    calls
        .run(&["send", "hi", "--conversation", "0"], "", false)
        .await;
    calls
        .run(&["send", "hi", "--conversation", "42"], "", true)
        .await;
    calls
        .run(
            &["hook", "--conversation", "43"],
            r#"{"stage":"编译","summary":"完成","event_id":"compile","conversation":99}"#,
            true,
        )
        .await;
    let tools = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"chat_update_message","arguments":{"message_id":21,"text":"ok","conversation":44}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"chat_get_updates","arguments":{"scope":"all"}}}
"#;
    calls.run(&["mcp"], tools, true).await;
    let data = calls.run(&["get-file", "21"], "", true).await;
    assert_eq!(data[0]["url"], "https://example.invalid/object");
    assert_eq!(
        *calls.conversations.lock().unwrap(),
        [
            Some("42".into()),
            Some("43".into()),
            Some("44".into()),
            None,
            None
        ]
    );
    let log = calls.log.lock().unwrap();
    assert!(log[3].0.contains("scope=all"));
    assert!(log[4].0.ends_with("getFile?message_id=21"));
    assert!(
        log.iter()
            .all(|(_, _, body)| !body.contains("conversation"))
    );
}

#[cfg(unix)]
#[tokio::test]
async fn group_jobs_and_controls_are_bound_to_authorized_senders() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("bridge.json");
    fs::write(&config,json!({
        "state":dir.path().join("state.json"),"offset":0,"default":"echo",
        "groups":{"42":{"users":[7,8],"sessions":["echo"]}},
        "sessions":{"echo":{"program":"/bin/sh","args":["-c","printf '%s ' \"$CHAT_CONTEXT\"; cat"]},"hidden":{"program":"/bin/false"}}
    }).to_string()).unwrap();
    let group =
        |sender, text: &str| json!({"conversation":42,"sender":sender,"alias":"demo","text":text});
    let calls = Calls::with_updates(
        vec![
            group(7, "@demo 任务"),
            group(8, "/cancel 10"),
            group(7, "@demo /cancel/10"),
            group(7, "/retry 10"),
            group(7, "/retry/10"),
            group(9, "@demo 别人"),
            group(7, "@demo /sessions"),
            group(8, "@demo 我"),
            json!({"conversation":2,"sender":7,"text":"私聊"}),
            json!({"conversation":43,"sender":7,"alias":"demo","text":"别群"}),
        ],
        false,
    )
    .await;
    let args = ["bridge", config.to_str().unwrap(), "--once"];
    calls.run(&args, "", true).await;
    calls.run(&args, "", true).await;
    let records = calls.log.lock().unwrap();
    let targets = calls.conversations.lock().unwrap();
    let sent = records
        .iter()
        .zip(targets.iter())
        .filter(|((url, _, _), _)| url.ends_with("sendMessage"))
        .map(|((_, key, body), target)| {
            let reply: Value = serde_json::from_str(body).unwrap();
            assert_eq!(
                target.as_deref(),
                if reply["reply_to"] == 18 {
                    None
                } else {
                    Some("42")
                }
            );
            assert!(!body.contains("hidden"));
            (key.as_str(), reply["text"].as_str().unwrap().to_owned())
        })
        .collect::<Vec<_>>();
    assert_eq!(sent.len(), 8);
    assert!(sent[0].1.contains("没有匹配"));
    assert!(sent[1].1.contains("chat-action:/retry/10"));
    assert!(sent[2].1.contains("chat-action:/cancel/13"));
    assert_eq!(sent[5].1, "42/7/echo 任务");
    assert_ne!(sent[2].0, sent[5].0);
    assert_eq!(sent[6].1, "42/8/echo 我");
    assert_eq!(sent[7].1, "echo 私聊");
}

#[cfg(unix)]
#[tokio::test]
async fn stream_edits_the_same_message_at_most_once_per_tick_then_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("bridge.json");
    fs::write(&config,json!({
        "state":dir.path().join("state.json"),"offset":0,"default":"text",
        "sessions":{"text":{"program":"/bin/sh","args":["-c","cat; printf 阶段; sleep 1.5; printf 完成"],"stream":true}}
    }).to_string()).unwrap();
    let calls = Calls::start(vec!["开始"], false).await;
    calls
        .run(&["bridge", config.to_str().unwrap(), "--once"], "", true)
        .await;
    let records = calls.log.lock().unwrap();
    let edits = records
        .iter()
        .filter(|(url, _, _)| url.ends_with("/editMessage"))
        .map(|(_, _, body)| serde_json::from_str::<Value>(body).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0]["text"], "任务 #10 · text · 执行中\n\n开始阶段");
    assert_eq!(edits[1]["text"], "开始阶段完成");
    assert!(edits.iter().all(|e| e["message_id"] == 21));
}

#[tokio::test]
async fn only_sanitized_fields_reach_a_fixed_loopback_callback() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("bridge.json");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(vec![]));
    let captured = requests.clone();
    let app = Router::new().fallback(
        move |uri: Uri, headers: HeaderMap, Json(request): Json<Value>| {
            let captured = captured.clone();
            async move {
                captured
                    .lock()
                    .unwrap()
                    .push((uri.clone(), headers, request));
                if uri.path() == "/redirect" {
                    return (
                        StatusCode::TEMPORARY_REDIRECT,
                        [("location", "/wrong")],
                        Json(json!({})),
                    );
                }
                (
                    StatusCode::OK,
                    [("location", "/wrong")],
                    Json(json!({"text":"已收到"})),
                )
            }
        },
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let setup = |url: &str| {
        fs::write(&config,json!({
        "state":dir.path().join("state.json"),"offset":0,"default":"notify",
        "sessions":{"notify":{"webhook":format!("{url}/ok")},"bad":{"webhook":format!("{url}/redirect")}}
    }).to_string()).unwrap()
    };
    let calls=Calls::with_updates(vec![
        json!({"conversation":2,"sender":7,"text":"附件","private":"PRIVATE","attachment":{"filename":"开发.txt","size":1,"checksum":"abc","media_type":"text/plain"}}),
        json!({"conversation":2,"sender":7,"text":"@bad 重定向"}),
    ],false).await;
    let args = ["bridge", config.to_str().unwrap(), "--once"];
    setup("http://example.invalid");
    calls.run(&args, "", false).await;
    assert_eq!(calls.log.lock().unwrap().len(), 0);
    setup(&url);
    calls.run(&args, "", true).await;
    let sent = requests.lock().unwrap();
    assert_eq!(sent.len(), 2);
    assert!(
        sent.iter()
            .all(|(_, headers, data)| !headers.contains_key("authorization")
                && !data.to_string().contains("PRIVATE"))
    );
    assert_eq!(sent[0].2["context"], "notify");
    assert_eq!(sent[0].2["attachment"]["filename"], "开发.txt");
    let replies = calls.log.lock().unwrap();
    assert!(replies.iter().any(|(_, _, body)| body.contains("已收到")));
    assert!(
        replies
            .iter()
            .any(|(_, _, body)| body.contains("chat-action:/retry/11"))
    );
}

#[cfg(unix)]
#[tokio::test]
async fn cancel_stops_an_active_child_while_the_bridge_is_listening() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("bridge.json");
    let ready = dir.path().join("ready");
    fs::write(&config,json!({
        "state":dir.path().join("state.json"),"offset":0,"default":"slow",
        "sessions":{"slow":{"program":"/bin/sh","cwd":dir.path(),"args":["-c","cat >/dev/null; echo $$ >ready; exec sleep 10"]}}
    }).to_string()).unwrap();
    let calls = Calls::with_updates(
        vec![
            json!({"text":"执行"}),
            json!({"text":"/cancel 10","wait":ready}),
        ],
        false,
    )
    .await;
    let mut bridge = Command::new(env!("CARGO_BIN_EXE_chat-bot"))
        .arg("bridge")
        .arg(config)
        .env("CHAT_BOT_URL", &calls.url)
        .env("CHAT_BOT_TOKEN", "TEST_ONLY")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    timeout(Duration::from_secs(6), async {
        while !calls
            .log
            .lock()
            .unwrap()
            .iter()
            .any(|(_, _, body)| body.contains("已取消"))
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let pid = fs::read_to_string(ready).unwrap();
        while Command::new("kill")
            .args(["-0", pid.trim()])
            .stderr(Stdio::null())
            .status()
            .await
            .unwrap()
            .success()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    bridge.kill().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn revoked_group_session_drops_both_pending_results_and_queued_work() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("bridge.json");
    let authorize = |name: &str| {
        fs::write(&config,json!({
        "state":dir.path().join("state.json"),"offset":0,"default":"echo",
        "groups":{"42":{"users":[7],"sessions":[name]}},
        "sessions":{
            "echo":{"program":"/bin/sh","cwd":dir.path(),"args":["-c","echo started >> jobs; cat"]},
            "other":{"program":"/bin/cat"}
        }
    }).to_string()).unwrap()
    };
    let calls = Calls::with_updates(
        vec![json!({"conversation":42,"sender":7,"alias":"demo","text":"@demo 输入"}); 2],
        true,
    )
    .await;
    let args = ["bridge", config.to_str().unwrap(), "--once"];
    authorize("echo");
    calls.run(&args, "", false).await;
    authorize("other");
    calls.run(&args, "", true).await;
    assert_eq!(
        fs::read_to_string(dir.path().join("jobs")).unwrap(),
        "started\n"
    );
    assert_eq!(
        calls
            .log
            .lock()
            .unwrap()
            .iter()
            .filter(|(url, _, _)| url.ends_with("sendMessage"))
            .count(),
        1
    );
}
