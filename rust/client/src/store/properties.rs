use super::*;
use proptest::prelude::*;
use serde_json::json;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn ready_matches_fifo_across_failures_retries_and_accounts(
        input in prop::collection::vec((1..5i64, 1..14i64, 0..4u8), 0..65),
        busy in prop::collection::vec(1..14i64, 0..10), limit in 0..=16usize
    ) {
        let mut store = Store::initialize(Connection::open_in_memory().unwrap()).unwrap();
        let mut expected = Vec::new();
        let mut seen = busy.clone();
        for (seq, (user, room, op)) in input.into_iter().enumerate() {
            let id = seq as i64 + 1;
            let payload = json!({"client_id":id,"conversation":room,"text":format!("消息{id}")});
            store.login(user, None).unwrap();
            store.enqueue(&payload, None).unwrap();
            if op == 1 || op == 2 {
                store.failure(id, "失败", Some(-32015)).unwrap();
            }
            if op == 2 {
                prop_assert!(store.retry(id).unwrap());
            }
            if op == 3 {
                prop_assert!(store.remove(id).unwrap());
            }
            if user == 1 && matches!(op, 0 | 2) && !seen.contains(&room) {
                seen.push(room);
                expected.push(payload);
            }
        }
        store.login(1, None).unwrap();
        expected.truncate(limit);
        prop_assert_eq!(store.ready(&busy, limit).unwrap(), expected);
    }

    #[test]
    fn old_draft_ack_and_queued_send_preserve_newer_typing(
        edited in 1..i64::MAX - 1, gap in 1..1000i64, text in "[a-z字]{1,32}"
    ) {
        let mut store = Store::initialize(Connection::open_in_memory().unwrap()).unwrap();
        store.login(1, None).unwrap();
        let submitted = Draft {
            conversation: 7,
            text: "已发".into(),
            edited,
            ..Default::default()
        };
        let newer = Draft {
            edited: edited.saturating_add(gap),
            text,
            ..submitted.clone()
        };
        store.save(&submitted, true).unwrap();
        store.save(&newer, true).unwrap();
        prop_assert!(!store.adjust_draft(edited, &submitted).unwrap());
        store
            .enqueue(
                &json!({"client_id":1,"conversation":7,"text":submitted.text}),
                Some(&submitted),
            )
            .unwrap();
        prop_assert_eq!(store.drafts(true).unwrap(), [json!(newer)]);
    }
}
