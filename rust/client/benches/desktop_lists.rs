use chat_client::{Readers, Receipt, Receipts};
use serde_json::json;
use std::{hint::black_box, time::Instant};

fn main() {
    let previews: Vec<_> = (0..5000)
        .map(|id| format!("{} {id}", "产品发布 测试需求 研发进度 ".repeat(3)))
        .collect();
    for query in ["没有匹配", "产品", "hello"] {
        let filter = chat_client::RoomFilter::new(query);
        let mut samples = [0.; 11];
        for sample in &mut samples {
            let start = Instant::now();
            let hits = previews
                .iter()
                .filter(|text| filter.matches(&["张三", "alice", "Test", black_box(text)]))
                .count();
            *sample = start.elapsed().as_secs_f64() * 1e6;
            assert_eq!(hits, if query == "产品" { 5000 } else { 0 });
        }
        samples.sort_by(f64::total_cmp);
        println!("5000 {query} {:.1} us/filter", samples[5]);
    }

    for members in [8, 128, 1024] {
        let roster: Vec<_> = (2..=members + 1)
            .map(|id| json!({"id":id, "joined_message_id":id % 32}))
            .collect();
        let history = json!({"read_positions":(2..=members+1).map(|id| json!({"user":id,"message":100 + id % 8})).collect::<Vec<_>>()});
        let mut receipts = Receipts::default();
        receipts.set_readers(Readers::Group);
        receipts.replace_members(&roster);
        receipts.merge_history(&history, 1);
        for (label, first, reload) in [
            ("read", 51, false),
            ("unread", 108, false),
            ("mixed", 83, false),
            ("reload", 83, true),
        ] {
            let mut samples = [0.; 11];
            for sample in &mut samples {
                let started = Instant::now();
                for _ in 0..100 {
                    if reload {
                        receipts.replace_members(black_box(&roster));
                    }
                    let read = (first..first + 50)
                        .filter(|&id| {
                            black_box(&receipts).status(black_box(id), true, false)
                                == Some(Receipt::Read)
                        })
                        .count();
                    assert_eq!(read, (108_i64 - first).clamp(0, 50) as usize);
                }
                *sample = started.elapsed().as_secs_f64() * 1e9 / 100.;
            }
            samples.sort_by(f64::total_cmp);
            println!("{members} {label} {:.1} ns/page", samples[5]);
        }
    }
}
