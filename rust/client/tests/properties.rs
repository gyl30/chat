//! 用独立的逐条模型检查跨设备事件、撤回和频道权限。
use chat_client::{
    Draft, MessageRevision, PageChanges, Posting, Readers, Receipt, Receipts, RoomFilter, Typing,
    channel::{Access, Channel, ChannelLookup, ChannelPage},
    conversation_preview, preview_prefix, validate_registration,
};
use proptest::prelude::*;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use unicode_segmentation::UnicodeSegmentation;

proptest! {
    #[test]
    fn direct_receipts_only_advance_for_the_other_party(
        events in prop::collection::vec((1..6i64, 0..40i64), 0..65)
    ) {
        let mut receipts = Receipts::default();
        receipts.set_readers(Readers::Direct(2));
        let mut last = 0;
        for (user, id) in events {
            let previous = last;
            if user == 2 {
                last = last.max(id);
            }
            let delta = receipts.observe(&json!({"user":user,"message":id}), 1);
            prop_assert_eq!(delta, (previous < last).then_some(previous + 1..=last));
            prop_assert_eq!(receipts.status(last + 1, true, false), Some(Receipt::Sent));
            if last > 0 {
                prop_assert_eq!(receipts.status(last, true, false), Some(Receipt::Read));
            }
        }
    }

    #[test]
    fn membership_and_expiry_remove_only_affected_typing_indicators(
        events in prop::collection::vec((0..5u8, 1..6i64, 0..=5u64), 1..60)
    ) {
        let mut typing = Typing::default();
        let start = Instant::now();
        let mut seconds = 0;
        let mut expiry = BTreeMap::new();
        for (op, user, elapsed) in events {
            seconds += elapsed;
            let now = start + Duration::from_secs(seconds);
            match op {
                0..=2 => {
                    let room = if op == 2 { 8 } else { 7 };
                    let event =
                        json!({"user":user, "username":"甲", "conversation":room, "typing":op!=1});
                    typing.observe(&event, 7, 1, now);
                    if op == 0 && user != 1 {
                        expiry.insert(user, seconds + 5);
                    } else if op == 1 {
                        expiry.remove(&user);
                    }
                }
                3 => {
                    typing.update_presence(&json!({"user":user,"online":false}));
                    expiry.remove(&user);
                }
                _ => {
                    typing.retain_members(&[json!({"id":user})]);
                    expiry.retain(|&id, _| id == user);
                }
            }
            expiry.retain(|_, until| *until > seconds);
            typing.expire(now);
            prop_assert_eq!(typing.status(true).is_some(), !expiry.is_empty());
        }
    }

    #[test]
    fn targeted_channel_refresh_preserves_other_pages(
        n in 1..100i64, target in 1..110i64, exists in any::<bool>()
    ) {
        let row = |conversation, subscribed| Channel {
            conversation,
            subscribed,
            title: "同名频道".into(),
            owner: 1,
            subscriber_count: 0,
            owner_username: "甲".into(),
        };
        let mut rows: Vec<_> = (1..=n).rev().map(|id| row(id, false)).collect();
        let page = ChannelPage {
            channels: (1..=target)
                .rev()
                .skip(usize::from(!exists))
                .take(3)
                .map(|id| row(id, true))
                .collect(),
            next: 0,
        };
        ChannelLookup(target).apply(page, &mut rows, |r| r.conversation);
        let actual: Vec<_> = rows
            .iter()
            .map(|r| (r.conversation, r.subscribed))
            .collect();
        let expected: Vec<_> = (1..=n)
            .rev()
            .filter(|&id| exists || id != target)
            .map(|id| (id, id == target))
            .collect();
        prop_assert_eq!(actual, expected);
    }

    #[test]
    fn group_mute_ends_on_time_and_exempts_moderators(
        role in 0..=2i64, muted in any::<bool>(),
        minutes in -50..50i64, permanent in any::<bool>()
    ) {
        let now = Instant::now();
        let clock = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
        let until = if permanent { -1 } else { clock + minutes * 60_000 };
        let room = json!({"kind":"group","speech_role":role,"group_muted":muted,"speech_until":until});
        match (role, muted, permanent, minutes) {
            (0, true, _, _) => prop_assert_eq!(Posting::for_room(&room), Posting::GroupMuted),
            (0, false, true, _) => prop_assert_eq!(Posting::for_room(&room), Posting::Banned),
            (0, false, false, 1..) => {
                let Posting::MutedUntil(end, _) = Posting::for_room(&room) else {
                    return Err(TestCaseError::fail("应按时解除禁言"));
                };
                let expected = now + Duration::from_secs(minutes as u64 * 60);
                prop_assert!(expected.max(end) - expected.min(end) < Duration::from_secs(1));
            }
            _ => prop_assert_eq!(Posting::for_room(&room), Posting::Allowed),
        }
    }

    #[test]
    fn sidebar_matches_lowercase_substrings(
        fields in prop::collection::vec("(A|b|K|İ|Σ|ς|🐈|雨|。| |1){0,90}", 0..6),
        query in "(a|B|k|i|İ|Σ|🐈|雨|。| |1){0,6}"
    ) {
        let filter = RoomFilter::new(&query);
        let needle = query.trim().to_lowercase();
        let expected = needle.is_empty() || fields.iter().any(|f| f.to_lowercase().contains(&needle));
        let fields = fields.iter().map(String::as_str).collect::<Vec<_>>();
        prop_assert_eq!(filter.matches(&fields), expected);
    }

    #[test]
    fn receipts_follow_current_members_and_monotone_positions(
        events in prop::collection::vec((0..5u8, 1..10i64, 0..45i64), 1..80)
    ) {
        let mut receipts = Receipts::default();
        let mut joined = BTreeMap::new();
        let mut positions = [0; 10];
        receipts.set_readers(Readers::Group);
        for (op, user, mid) in events {
            match op {
                0 | 1 => {
                    if op == 0 {
                        joined.remove(&user);
                    } else {
                        joined.insert(user, mid);
                    }
                    let members = joined
                        .iter()
                        .map(|(id, after)| json!({"id":id,"joined_message_id":after}))
                        .collect::<Vec<_>>();
                    receipts.replace_members(&members);
                }
                _ => {
                    let row = json!({"user":user,"message":mid});
                    if op == 2 {
                        receipts.merge_history(&json!({"read_positions":[row]}), 1);
                    } else {
                        receipts.observe(&row, 1);
                    }
                    if user != 1 {
                        let last = &mut positions[user as usize];
                        *last = mid.max(*last);
                    }
                }
            }
            for id in 1..=45 {
                let seen = joined
                    .iter()
                    .any(|(&u, &after)| id > after && positions[u as usize] >= id);
                prop_assert_eq!(
                    receipts.status(id, true, false),
                    Some(if seen { Receipt::Read } else { Receipt::Sent })
                );
                prop_assert_eq!(receipts.status(id, false, false), None);
                prop_assert_eq!(receipts.status(id, true, true), None);
            }
        }
    }

    #[test]
    fn stale_history_cannot_undo_edits_deletion_or_votes(
        events in prop::collection::vec((0..5u8, 1..16i64), 1..64)
    ) {
        let mut pages = PageChanges::default();
        pages.begin(7);
        pages.begin(8);
        let (mut deleted, mut edited, mut poll) = (false, 0, 0);
        for (kind, rev) in events {
            match kind {
                0 => {
                    deleted = true;
                    pages.record(&json!({"id":2,"deleted":true}));
                }
                1 => {
                    pages.record(&json!({"id":2}));
                }
                2 => {
                    edited = edited.max(rev);
                    pages.record(&json!({"id":2,"edited_at":rev}));
                }
                _ => {
                    poll = poll.max(rev);
                    pages.record_poll(2, &json!({"revision":rev}));
                }
            }
            let expected = if deleted {
                MessageRevision::Deleted
            } else if edited > 0 {
                MessageRevision::Edited(edited)
            } else {
                MessageRevision::Original
            };
            prop_assert_eq!(
                pages.get(2).map(MessageRevision::of).unwrap_or_default(),
                expected
            );
            prop_assert_eq!(
                pages
                    .poll(2)
                    .and_then(|p| p["revision"].as_i64())
                    .unwrap_or(0),
                poll
            );
        }
        pages.finish_reply(7);
        prop_assert_eq!(pages.poll(2).is_some(), poll > 0);
        pages.finish_failed();
        prop_assert!(pages.get(2).is_none() && pages.poll(2).is_none());
    }

    #[test]
    fn channel_owner_alone_can_post_and_no_read_receipts_leak(
        role in -5..=5i64, id in 1..=i64::MAX, muted in any::<bool>()
    ) {
        let room = json!({"kind":"channel","speech_role":role,"group_muted":muted});
        prop_assert_eq!(Access::of(&room).writable(), role == 2);
        prop_assert_eq!(
            Posting::for_room(&room).writable(),
            role == 2
        );
        prop_assert_eq!(Readers::of(&room), Readers::None);
        let mut lookup = ChannelLookup(id).params();
        prop_assert_eq!(ChannelLookup::from_params(&lookup).map(|c| c.0), Some(id));
        lookup["query"] = Value::from("");
        prop_assert!(ChannelLookup::from_params(&lookup).is_none());
    }

    #[test]
    fn picture_caption_keeps_special_drafts_separate(
        markdown in any::<bool>(), mention_all in any::<bool>(), reply_to in 0..5i64,
        n in prop_oneof![0..1050usize, Just(1024), Just(1025)]
    ) {
        let draft = Draft {
            text: "字".repeat(n),
            markdown,
            mention_all,
            reply_to,
            ..Default::default()
        };
        let plain = !markdown && !mention_all && (1..=1024).contains(&n);
        prop_assert_eq!(
            draft.picture_caption(),
            plain.then_some(draft.text.as_str())
        );
        let msg = draft.message();
        prop_assert_eq!(msg["reply_to"].as_i64(), (reply_to > 0).then_some(reply_to));
        prop_assert_eq!(msg["markdown"].as_bool(), Some(markdown));
        prop_assert_eq!(msg["mention_all"].as_bool(), Some(mention_all));
    }

    #[test]
    fn preview_keeps_graphemes_and_hides_retracted_content(
        text in "(👩‍💻|🇨🇳|é|[a-z]|字|\\n){0,80}", limit in 0..80usize
    ) {
        let reference: String = text.graphemes(true).take(limit).collect();
        prop_assert_eq!(preview_prefix(&text, limit), reference);
        let deleted = json!({"deleted":true,"text":text,"attachment":{"filename":text},"caption":text});
        prop_assert_eq!(conversation_preview(&deleted), "消息已撤回");
    }

    #[test]
    fn registration_uses_byte_limits_and_never_trims_passwords(
        user in "(a|雨|🐈){1,70}", pass in "( |密|🐈){1,80}", same in any::<bool>()
    ) {
        let mut confirm = pass.clone();
        if !same {
            confirm.push(' ');
        }
        prop_assert_eq!(
            validate_registration(&user, &pass, &confirm).is_ok(),
            user.len() <= 64 && pass.len() <= 72 && same
        );
    }
}
