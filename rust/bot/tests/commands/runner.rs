use super::*;

fn runner_config(dir: &tempfile::TempDir, script: &str, stream: bool) -> std::path::PathBuf {
    let config = dir.path().join("bridge.json");
    fs::write(
        &config,
        json!({
            "state":dir.path().join("state.json"),"offset":0,"default":"build",
            "sessions":{"build":{"program":"/bin/sh","cwd":dir.path(),"args":["-eu","-c",script],
                "adapter":"runner","stream":stream,"timeout_seconds":4}},
            "groups":{"42":{"users":[7,8],"sessions":["build"]}}
        })
        .to_string(),
    )
    .unwrap();
    config
}

#[tokio::test]
async fn runner_streams_then_delivers_only_complete_validated_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let config = runner_config(
        &dir,
        r#"
test -z "${CHAT_BOT_TOKEN-}"
test -z "${CHAT_MERGE_ID-}"
test -z "${CHAT_RETRY-}"
prompt=$(cat)
cd "$CHAT_OUTPUT_DIR"
echo '{"progress":"正在构建"}'
echo artifact >delivery.zip
case "$prompt" in
  build) sleep 1.4; echo sample > preview.png ;;
  link) ln -s /etc/hosts preview.png ;;
  large) truncate -s 8388609 preview.png ;;
  bad) echo '{"text":"不应发送","files":["../preview.png"]}'; exit ;;
  extra) echo '{"text":"不应发送","files":["delivery.zip"]}' ;;
esac
echo '{"text":"等待验收","waiting":true,"files":["delivery.zip","preview.png"]}'
"#,
        true,
    );
    let calls = Calls::with_updates(
        ["build", "link", "large", "bad", "extra"]
            .into_iter()
            .map(|p| group(7, p))
            .collect(),
        false,
    )
    .await;
    calls
        .run(&["bridge", config.to_str().unwrap(), "--once"], "", true)
        .await;
    let log = calls.log.lock().unwrap();
    let targets = calls.conversations.lock().unwrap();
    let files = log
        .iter()
        .zip(targets.iter())
        .filter(|((url, _, _), _)| url.ends_with("/sendPhoto") || url.ends_with("/sendDocument"))
        .collect::<Vec<_>>();
    assert_eq!(files.len(), 2);
    for ((_, key, body), target) in files {
        assert_eq!(target.as_deref(), Some("42"));
        assert!(key.starts_with("runner-10-"));
        assert!(body.contains("name=\"reply_to\"\r\n\r\n10\r\n"));
    }
    let edits = log
        .iter()
        .filter(|(url, _, _)| url.ends_with("/editMessage"))
        .map(|(_, _, body)| body)
        .collect::<Vec<_>>();
    assert_eq!(edits.iter().filter(|e| e.contains("执行失败")).count(), 4);
    assert!(
        edits
            .iter()
            .any(|e| e.contains("正在构建") && e.contains("chat-action:/pause/10"))
    );
    assert!(edits.iter().any(|e| e.contains("等待验收")
        && e.contains("/merge 10")
        && !e.contains("chat-action:/merge")));
}

#[tokio::test]
async fn retry_after_partial_delivery_reuses_upload_keys_and_original_reply() {
    let dir = tempfile::tempdir().unwrap();
    let config = runner_config(
        &dir,
        r#"
cat >/dev/null
case "$CHAT_UPDATE_ID" in
  10) test -z "${CHAT_RETRY-}" ;;
  12) test "$CHAT_RETRY" = 1 ;;
esac
cd "$CHAT_OUTPUT_DIR"
echo bundle >delivery.zip
echo preview >preview.png
echo '{"text":"验收成功","waiting":true,"files":["delivery.zip","preview.png"]}'
"#,
        false,
    );
    let calls = Calls::with_updates(vec![private("build")], true).await;
    let args = ["bridge", config.to_str().unwrap(), "--once"];
    calls.run(&args, "", true).await;
    calls
        .messages
        .lock()
        .unwrap()
        .extend([private("/merge 10"), private("/retry 10")]);
    calls.run(&args, "", true).await;
    let replies = sent(&calls);
    let texts = replies
        .iter()
        .map(|(_, b)| b["text"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert!(texts.iter().any(|t| t.contains("附件交付失败")));
    assert!(
        texts
            .iter()
            .any(|t| t.contains("请指定等待确认的开发任务号"))
    );
    assert!(
        texts
            .iter()
            .any(|t| t.contains("验收成功") && t.contains("chat-action:/merge/12"))
    );
    let log = calls.log.lock().unwrap();
    for method in ["/sendDocument", "/sendPhoto"] {
        let files = log
            .iter()
            .filter(|(url, _, _)| url.ends_with(method))
            .collect::<Vec<_>>();
        assert_eq!(files.len(), 2);
        assert!(!files[0].1.is_empty());
        assert_eq!(files[0].1, files[1].1);
        assert!(
            files
                .iter()
                .all(|(_, _, body)| body.contains("name=\"reply_to\"\r\n\r\n10\r\n"))
        );
    }
}

#[tokio::test]
async fn only_owner_can_merge_the_current_verified_runner_revision_once() {
    let dir = tempfile::tempdir().unwrap();
    let config = runner_config(
        &dir,
        r#"
prompt=$(cat)
if [ -n "${CHAT_MERGE_ID-}" ]; then
    test -z "${CHAT_SENDER-}"
    echo "$CHAT_MERGE_ID" >> merges
    if [ ! -f first ]; then
        touch first
        echo '{"error":"基线变更"}'
        exit 1
    fi
    echo '{"text":"合并成功"}'
else
    echo '{"text":"已验收","waiting":true}'
fi
"#,
        false,
    );
    let calls = Calls::with_updates(vec![group(7, "@demo build")], false).await;
    let args = ["bridge", config.to_str().unwrap(), "--once"];
    calls.run(&args, "", true).await;
    calls.messages.lock().unwrap().extend([
        group(7, "/merge 10"),
        group(8, "/continue 10 其他人"),
        group(7, "/continue 10 修正"),
        private("/merge 10"),
    ]);
    calls.run(&args, "", true).await;
    let merges = dir.path().join("merges");
    assert!(!merges.exists());
    calls.messages.lock().unwrap().extend([
        private("/merge 13"),
        private("/merge 13"),
        group(7, "/continue 13 处理中"),
    ]);
    calls.run(&args, "", true).await;
    assert_eq!(fs::read_to_string(&merges).unwrap(), "13\n");
    calls.messages.lock().unwrap().push(private("/merge/13"));
    calls.run(&args, "", true).await;
    calls.messages.lock().unwrap().extend([
        private("/merge 13"),
        private("/retry 15"),
        group(7, "/status 13"),
    ]);
    calls.run(&args, "", true).await;
    assert_eq!(fs::read_to_string(&merges).unwrap(), "13\n13\n");
    let replies = sent(&calls);
    for text in ["基线变更", "合并成功"] {
        assert!(
            replies
                .iter()
                .any(|(target, b)| target.is_none() && b["text"].as_str().unwrap().contains(text))
        );
    }
    assert!(
        replies
            .iter()
            .any(|(target, b)| target.as_deref() == Some("42")
                && b["text"].as_str().unwrap().contains("已完成"))
    );
}

#[tokio::test]
async fn pausing_runner_stops_children_and_resume_reuses_the_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let config = runner_config(
        &dir,
        r#"
test -z "${CHAT_RETRY-}"
echo "$CHAT_MESSAGE_ID $CHAT_UPDATE_ID $(cat)" >> tasks
if [ "$CHAT_UPDATE_ID" = 10 ]; then
    test "$CHAT_OUTPUT_DIR" != "$CHAT_SCRATCH_DIR"
    mkdir "$CHAT_SCRATCH_DIR/build"
    echo "$CHAT_SCRATCH_DIR" >scratch
    (sleep 1; touch leftover) &
    echo ready >ready
    wait
fi
echo '{"text":"已恢复"}'
"#,
        true,
    );
    let calls=Calls::with_updates(vec![group(7,"build"),json!({"conversation":42,"sender":7,"alias":"demo","text":"/pause 10","wait":dir.path().join("ready")})],false).await;
    let mut bridge = Command::new(env!("CARGO_BIN_EXE_chat-bot"))
        .arg("bridge")
        .arg(&config)
        .env("CHAT_BOT_URL", &calls.url)
        .env("CHAT_BOT_TOKEN", "TEST_ONLY")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    timeout(Duration::from_secs(6), async {
        while !sent(&calls).iter().any(|(_, b)| {
            b["text"]
                .as_str()
                .unwrap()
                .contains("chat-action:/resume/10")
        }) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    bridge.kill().await.unwrap();
    assert!(!dir.path().join("leftover").exists());
    let scratch = fs::read_to_string(dir.path().join("scratch")).unwrap();
    assert!(!std::path::Path::new(scratch.trim()).exists());
    calls.messages.lock().unwrap().extend([
        group(8, "/resume 10"),
        group(7, "/resume 10"),
        group(7, "/resume 10"),
    ]);
    calls
        .run(&["bridge", config.to_str().unwrap(), "--once"], "", true)
        .await;
    assert_eq!(
        sent(&calls)
            .iter()
            .filter(|(_, b)| b["reply_to"] == 13)
            .count(),
        1
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("tasks")).unwrap(),
        "10 10 build\n10 13 build\n"
    );
}

#[tokio::test]
async fn a_full_waiting_queue_can_still_merge() {
    let dir = tempfile::tempdir().unwrap();
    let config = runner_config(
        &dir,
        r#"
if [ -n "${CHAT_MERGE_ID-}" ]; then
    echo "$CHAT_MERGE_ID" >merged
    echo '{"text":"已合并"}'
elif [ "$(cat)" = build ]; then
    echo '{"text":"已验收","waiting":true}'
else
    echo '{"text":"完成"}'
fi
"#,
        false,
    );
    let calls = Calls::with_updates(vec![private("done"); 64], false).await;
    let args = ["bridge", config.to_str().unwrap(), "--once"];
    calls.run(&args, "", true).await;
    calls
        .messages
        .lock()
        .unwrap()
        .extend(vec![private("build"); 64]);
    calls.run(&args, "", true).await;
    calls.messages.lock().unwrap().extend([
        private("overflow"),
        private("/merge 74"),
        private("/cancel 139"),
        private("/merge 74"),
        private("/merge 75"),
    ]);
    calls.run(&args, "", true).await;
    let replies = sent(&calls);
    assert!(
        replies
            .iter()
            .any(|(_, b)| b["reply_to"] == 138 && b["text"].as_str().unwrap().contains("已满"))
    );
    assert!(
        replies
            .iter()
            .any(|(_, b)| b["reply_to"] == 140 && b["text"].as_str().unwrap().contains("已取消"))
    );
    assert_eq!(
        replies
            .iter()
            .filter(|(_, b)| b["text"] == "已合并")
            .count(),
        2
    );
}

#[tokio::test]
async fn merge_cannot_be_interrupted_once_started() {
    let dir = tempfile::tempdir().unwrap();
    let config = runner_config(
        &dir,
        r#"
if [ -n "${CHAT_MERGE_ID-}" ]; then
    touch started
    while ! test -f proceed; do sleep 0.02; done
    echo '{"text":"合并成功"}'
else
    cat >/dev/null
    echo '{"text":"已验收","waiting":true}'
fi
"#,
        true,
    );
    let calls = Calls::with_updates(vec![private("build")], false).await;
    calls
        .run(&["bridge", config.to_str().unwrap(), "--once"], "", true)
        .await;
    calls.messages.lock().unwrap().push(private("/merge 10"));
    let mut bridge = Command::new(env!("CARGO_BIN_EXE_chat-bot"))
        .arg("bridge")
        .arg(&config)
        .env("CHAT_BOT_URL", &calls.url)
        .env("CHAT_BOT_TOKEN", "TEST_ONLY")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    timeout(Duration::from_secs(6), async {
        while !dir.path().join("started").is_file() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        calls.messages.lock().unwrap().push(private("/cancel 11"));
        while !sent(&calls).iter().any(|(_, b)| b["reply_to"] == 12) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        fs::write(dir.path().join("proceed"), "").unwrap();
        while !calls
            .log
            .lock()
            .unwrap()
            .iter()
            .any(|(url, _, body)| url.ends_with("/editMessage") && body.contains("合并成功"))
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    bridge.kill().await.unwrap();
    let replies = sent(&calls);
    assert!(replies.iter().any(|(_, b)| {
        b["reply_to"] == 11
            && !b["text"]
                .as_str()
                .unwrap()
                .contains("chat-action:/cancel/11")
    }));
    assert!(
        replies
            .iter()
            .any(|(_, b)| b["reply_to"] == 12 && b["text"].as_str().unwrap().contains("不可取消"))
    );
}
