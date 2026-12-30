//! 每次更新都会重画整个窗口，连续到达的消息应合并后再显示。
use chat_client::Event;
use iced::futures::{SinkExt, Stream, StreamExt};
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

const INTERVAL: Duration = Duration::from_millis(60);
const LIMIT: usize = 128;

/// 用户没有在等待的变化，可以稍后和其他变化一起显示。
fn can_wait(event: &Event) -> bool {
    match event {
        Event::Notification(..)
        | Event::Conversation(_)
        | Event::Reply {
            method: "mark_read",
            ..
        } => true,
        Event::Conversations(update) => !update.replace,
        _ => false,
    }
}

/// 保持事件顺序。空闲后的第一个事件和用户操作的结果立即送出。
pub(crate) fn batches(
    mut events: impl Stream<Item = Event> + Unpin + Send + 'static,
) -> impl Stream<Item = Vec<Event>> + Send {
    iced::stream::channel(1, async move |mut output| {
        let mut next = Instant::now();
        while let Some(event) = events.next().await {
            let mut waiting = can_wait(&event);
            let mut batch = vec![event];
            while waiting && batch.len() < LIMIT {
                let Ok(Some(event)) = timeout_at(next, events.next()).await else {
                    break;
                };
                waiting = can_wait(&event);
                batch.push(event);
            }
            if output.send(batch).await.is_err() {
                return;
            }
            // 操作结果随后带来的列表变化也属于这次操作，不推迟。
            next = Instant::now() + if waiting { INTERVAL } else { Duration::ZERO };
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use tokio::{sync::mpsc, time::advance};

    fn message(id: i64) -> Event {
        Event::Notification("message".into(), json!({"id":id}))
    }

    fn reply(method: &'static str) -> Event {
        Event::Reply {
            method,
            params: Value::Null,
            result: Value::Null,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_burst_is_merged_after_its_first_message() {
        let (events, source) = mpsc::unbounded_channel();
        let source = tokio_stream::wrappers::UnboundedReceiverStream::new(source);
        let mut batches = Box::pin(batches(source));
        let start = Instant::now();
        events.send(message(1)).unwrap();
        assert_eq!(batches.next().await.unwrap().len(), 1);
        assert_eq!(start.elapsed(), Duration::ZERO, "第一条消息不等待");
        events.send(reply("mark_read")).unwrap();
        events.send(message(2)).unwrap();
        events
            .send(Event::Conversations(Default::default()))
            .unwrap();
        events.send(message(3)).unwrap();
        let merged = batches.next().await.unwrap();
        assert!(matches!(&merged[..], [
            Event::Reply { .. },
            Event::Notification(_, a),
            Event::Conversations(_),
            Event::Notification(_, b),
        ] if a["id"] == 2 && b["id"] == 3));
        assert_eq!(start.elapsed(), INTERVAL);
        advance(INTERVAL).await;
        events.send(message(4)).unwrap();
        let resumed = Instant::now();
        assert_eq!(batches.next().await.unwrap().len(), 1);
        assert_eq!(resumed.elapsed(), Duration::ZERO, "停顿之后不再等待");
        drop(events);
        assert!(batches.next().await.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn results_of_user_actions_are_not_delayed() {
        let (events, source) = mpsc::unbounded_channel();
        let source = tokio_stream::wrappers::UnboundedReceiverStream::new(source);
        let mut batches = Box::pin(batches(source));
        let start = Instant::now();
        events.send(message(1)).unwrap();
        batches.next().await.unwrap();
        events.send(message(2)).unwrap();
        events.send(reply("get_messages")).unwrap();
        events.send(message(3)).unwrap();
        let batch = batches.next().await.unwrap();
        assert!(matches!(
            &batch[..],
            [
                Event::Notification(..),
                Event::Reply {
                    method: "get_messages",
                    ..
                }
            ]
        ));
        assert_eq!(batches.next().await.unwrap().len(), 1);
        assert_eq!(start.elapsed(), Duration::ZERO);
    }
}
