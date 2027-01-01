use super::*;

fn group(sender: u64, text: &str) -> Value {
    json!({"conversation":42,"sender":sender,"alias":"demo","text":text})
}

fn private(text: &str) -> Value {
    json!({"conversation":2,"text":text})
}

fn sent(calls: &Calls) -> Vec<(Option<String>, Value)> {
    let log = calls.log.lock().unwrap();
    let targets = calls.conversations.lock().unwrap();
    log.iter()
        .zip(targets.iter())
        .filter(|((url, _, _), _)| url.ends_with("/sendMessage"))
        .map(|((_, _, body), target)| (target.clone(), serde_json::from_str(body).unwrap()))
        .collect()
}

#[tokio::test]
async fn group_approval_survives_outage_and_only_owner_can_release_once() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("bridge.json");
    let jobs = dir.path().join("jobs");
    fs::write(
        &config,
        json!({
            "state":dir.path().join("state.json"),"offset":0,"default":"run",
            "sessions":{"run":{"program":"/bin/sh","cwd":dir.path(),"require_approval":true,
                "args":["-c","echo \"$CHAT_CONTEXT:$CHAT_UPDATE_ID\" >>jobs; cat"]}},
            "groups":{"42":{"users":[7,8],"sessions":["run"]}}
        })
        .to_string(),
    )
    .unwrap();
    let calls = Calls::with_updates(
        vec![
            group(7, "@demo 仅群内可见"),
            group(7, "/approve 10"),
            group(8, "/reject/10"),
            group(8, "/health"),
            private("/health"),
            private("/help"),
        ],
        true,
    )
    .await;
    let args = ["bridge", config.to_str().unwrap(), "--once"];
    calls.run(&args, "", false).await;
    calls.run(&args, "", true).await;
    assert!(!jobs.exists());
    let notices = sent(&calls);
    let mut owner_prompt = false;
    for (target, body) in &notices {
        let text = body["text"].as_str().unwrap();
        assert!(!text.contains("仅群内可见"));
        if text.contains("chat-action:/approve/10") {
            owner_prompt = true;
            assert!(target.is_none() && body["reply_to"].is_null());
            assert!(text.contains("chat-action:/reject/10"));
        }
    }
    assert!(owner_prompt);
    let reply = |id: u64| {
        notices.iter().find(|(_, b)| b["reply_to"] == id).unwrap().1["text"]
            .as_str()
            .unwrap()
    };
    assert!(reply(10).contains("待审批"));
    assert!(reply(13).contains("待审批 0"));
    assert!(reply(14).contains("待审批 1"));
    assert!(reply(15).contains("/approve") && reply(15).contains("/health"));
    calls.messages.lock().unwrap().extend([
        private("/approve"),
        private("/approve 10"),
        private("/approve/10"),
        private("/reject 10"),
    ]);
    calls.run(&args, "", true).await;
    calls.run(&args, "", true).await;
    assert_eq!(fs::read_to_string(jobs).unwrap(), "42/7/run:10\n");
    assert!(
        sent(&calls)
            .iter()
            .any(|(target, body)| target.as_deref() == Some("42")
                && body["reply_to"] == 10
                && body["text"] == "仅群内可见")
    );
}

#[tokio::test]
async fn rejection_is_final_and_retry_needs_fresh_consent() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("bridge.json");
    fs::write(
        &config,
        json!({
            "state":dir.path().join("state.json"),"offset":0,"default":"run",
            "sessions":{"run":{"program":"/bin/sh","cwd":dir.path(),"require_approval":true,
                "args":["-c","echo \"$CHAT_UPDATE_ID\" >>jobs; cat; exit 1"]}},
            "groups":{"42":{"users":[7],"sessions":["run"]}}
        })
        .to_string(),
    )
    .unwrap();
    let calls = Calls::with_updates(
        vec![
            group(7, "@demo 拒绝"),
            private("/reject/10"),
            group(7, "/retry 10"),
            private("第一次"),
            private("/approve/13"),
        ],
        false,
    )
    .await;
    let args = ["bridge", config.to_str().unwrap(), "--once"];
    calls.run(&args, "", true).await;
    assert!(
        sent(&calls)
            .iter()
            .any(|(target, body)| target.as_deref() == Some("42")
                && body["reply_to"] == 10
                && body["text"].as_str().unwrap().contains("已拒绝"))
    );
    calls
        .messages
        .lock()
        .unwrap()
        .extend([private("/retry 13"), private("/approve 13")]);
    calls.run(&args, "", true).await;
    assert_eq!(fs::read_to_string(dir.path().join("jobs")).unwrap(), "13\n");
    assert!(sent(&calls).iter().any(|(_, body)| {
        body["reply_to"] == 15
            && body["text"]
                .as_str()
                .unwrap()
                .contains("chat-action:/approve/15")
    }));
    calls.messages.lock().unwrap().push(private("/approve 15"));
    calls.run(&args, "", true).await;
    assert_eq!(
        fs::read_to_string(dir.path().join("jobs")).unwrap(),
        "13\n15\n"
    );
}
