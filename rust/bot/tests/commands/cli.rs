use super::*;
use std::os::unix::fs::PermissionsExt;

#[tokio::test]
async fn native_streams_only_publish_assistant_text_and_resume_the_right_session() {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("agent");
    fs::write(
        &program,
        r#"#!/bin/sh
set -eu
cat >/dev/null
echo "$CHAT_SESSION:$*" >>calls
case "$CHAT_SESSION" in
  code)
    echo '{"type":"thread.started","thread_id":"a-1"}'
    echo '{"type":"item.completed","item":{"type":"agent_message","text":"正在检查"}}'
    echo '{"type":"item.completed","item":{"type":"reasoning","text":"hidden"}}'
    echo '{"type":"item.completed","item":{"type":"agent_message","phase":"analysis","text":"hidden"}}'
    echo '{"type":"item.completed","item":{"type":"command_execution","text":"hidden"}}'
    sleep 1.5
    echo '{"type":"item.completed","item":{"type":"agent_message","text":"检查完成"}}'
    echo '{"type":"turn.completed"}'
    ;;
  review)
    echo '{"type":"system","subtype":"init","session_id":"b-2"}'
    echo '{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}'
    echo '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"正在复核"}}}'
    echo '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"hidden"}}}'
    echo '{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","text":"hidden"}]}}'
    echo '{"type":"assistant","parent_tool_use_id":"tool","message":{"role":"assistant","content":[{"type":"text","text":"hidden"}]}}'
    sleep 1.5
    echo '{"type":"result","subtype":"success","is_error":false,"session_id":"b-2","result":"复核完成"}'
    ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    let config = dir.path().join("bridge.json");
    fs::write(
        &config,
        json!({
            "state":dir.path().join("state.json"),"offset":0,"default":"code",
            "sessions":{
                "code":{"program":program,"cwd":dir.path(),"adapter":"codex","args":["-m","gpt-6-luna"],"stream":true},
                "review":{"program":program,"cwd":dir.path(),"adapter":"claude","stream":true}
            }
        })
        .to_string(),
    )
    .unwrap();
    let calls = Calls::start(vec!["开始", "@review 复核", "继续", "@review 继续"], false).await;
    calls
        .run(&["bridge", config.to_str().unwrap(), "--once"], "", true)
        .await;
    let args = fs::read_to_string(dir.path().join("calls")).unwrap();
    assert!(
        args.contains("--sandbox read-only")
            && args.contains("-m gpt-6-luna")
            && args.contains("resume a-1")
    );
    assert!(
        args.contains("--tools  ")
            && args.contains("--strict-mcp-config")
            && args.contains("--resume b-2")
    );
    let log = calls.log.lock().unwrap();
    let edits: Vec<_> = log
        .iter()
        .filter(|(url, _, _)| url.ends_with("editMessage"))
        .map(|(_, _, body)| {
            let edit: Value = serde_json::from_str(body).unwrap();
            edit["text"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(
        edits,
        [
            "任务 #10 · code · 执行中\n\n正在检查",
            "检查完成",
            "任务 #11 · review · 执行中\n\n正在复核",
            "复核完成",
            "任务 #12 · code · 执行中\n\n正在检查",
            "检查完成",
            "任务 #13 · review · 执行中\n\n正在复核",
            "复核完成",
        ]
    );
}

#[tokio::test]
async fn native_agents_reject_args_that_replace_the_sandbox() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("bridge.json");
    let calls = Calls::start(vec![], false).await;
    for adapter in ["codex", "claude"] {
        fs::write(&config,json!({
            "state":dir.path().join("state.json"),"offset":0,"default":"agent",
            "sessions":{"agent":{"program":"/bin/true","adapter":adapter,"args":["--sandbox","workspace-write"]}}
        }).to_string()).unwrap();
        calls
            .run(&["bridge", config.to_str().unwrap(), "--once"], "", false)
            .await;
    }
    assert!(calls.log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_named_context_never_inherits_the_configured_private_thread() {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("agent");
    fs::write(
        &program,
        r#"#!/bin/sh
set -eu
cat >/dev/null
echo "$*" >> calls
case "$CHAT_CONTEXT" in
  code) id=abc ;;
  *) id=def ;;
esac
echo "{\"type\":\"thread.started\",\"thread_id\":\"$id\"}"
echo '{"type":"item.completed","item":{"type":"agent_message","text":"完成"}}'
echo '{"type":"turn.completed"}'
"#,
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    let config = dir.path().join("bridge.json");
    fs::write(&config,json!({
        "state":dir.path().join("state.json"),"offset":0,"default":"code",
        "sessions":{"code":{"adapter":"codex","program":program,"thread_id":"abc","cwd":dir.path()}}
    }).to_string()).unwrap();
    let calls = Calls::start(
        vec![
            "开始",
            "/new review",
            "检查",
            "继续",
            "/switch main",
            "复查",
        ],
        false,
    )
    .await;
    calls
        .run(&["bridge", config.to_str().unwrap(), "--once"], "", true)
        .await;
    let args = fs::read_to_string(dir.path().join("calls")).unwrap();
    let lines = args.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 4);
    assert!(lines[0].contains("resume abc"));
    assert!(!lines[1].contains("resume"));
    assert!(lines[2].contains("resume def"));
    assert!(lines[3].contains("resume abc"));
}
