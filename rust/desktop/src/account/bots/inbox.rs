use super::*;
use std::cmp::Reverse;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Presence {
    Online,
    Busy,
    Approval,
    Offline,
}

fn presence(entry: &Value) -> Presence {
    if entry["online"] != true {
        return Presence::Offline;
    }
    match string(&entry["phase"]) {
        "PendingApproval" => Presence::Approval,
        "Running" | "Approved" | "Queued" => Presence::Busy,
        _ => Presence::Online,
    }
}

pub(super) struct Row {
    pub conversation: i64,
    pub task: i64,
    pub title: String,
}

pub(super) fn present(entries: &[Value]) -> (String, Vec<Row>) {
    if entries.is_empty() {
        return ("暂无上报状态的 Agent".into(), vec![]);
    }
    let labels: BTreeMap<_, _> = include_str!("../../../../../common/agent_phases.tsv")
        .lines()
        .filter_map(|s| s.split_once('\t'))
        .enumerate()
        .map(|(priority, (phase, label))| (phase, (priority, label)))
        .collect();
    let mut agents = BTreeMap::new();
    let mut tasks = BTreeMap::new();
    for entry in entries {
        let bot = number(&entry["bot_id"]);
        let state = agents.entry(bot).or_insert(Presence::Online);
        *state = (*state).max(presence(entry));
        let task = number(&entry["task"]);
        let key = (
            number(&entry["conversation"]),
            task,
            (task == 0).then_some(bot),
        );
        tasks.entry(key).or_insert_with(Vec::new).push(entry);
    }
    let count = |state| agents.values().filter(|&&s| s == state).count();
    let status = format!(
        "在线 {} · 忙碌 {} · 待审批 {} · 离线 {}",
        count(Presence::Online),
        count(Presence::Busy),
        count(Presence::Approval),
        count(Presence::Offline)
    );
    let mut rows = Vec::new();
    for ((conversation, task, _), members) in tasks {
        let mut lines = Vec::new();
        if members.len() > 1 {
            let done = members.iter().filter(|m| m["phase"] == "Completed").count();
            lines.push(format!("#{task} · 已完成 {done}/{}", members.len()));
        }
        let mut priority = labels.len();
        for member in members {
            let phase = string(&member["phase"]);
            let (rank, label) = labels.get(phase).copied().unwrap_or((labels.len(), phase));
            priority = priority.min(rank);
            let online = if member["online"] == true {
                "在线"
            } else {
                "离线"
            };
            let mut line = format!("{label} · {} · {online}", string(&member["name"]));
            if task > 0 {
                if lines.is_empty() {
                    line = format!("#{task} · {line}");
                }
                line += &format!(" · {}", string(&member["session"]));
            }
            lines.push(line);
        }
        rows.push((
            priority,
            Row {
                conversation,
                task,
                title: lines.join("\n"),
            },
        ));
    }
    rows.sort_by_key(|(priority, row)| (*priority, Reverse(row.task)));
    (status, rows.into_iter().map(|(_, row)| row).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inbox_counts_agents_once_and_groups_only_shared_tasks() {
        let data = json!([
            {"bot_id":1,"name":"甲","conversation":5,"task":10,"session":"dev","online":true,"phase":"Running"},
            {"bot_id":2,"name":"乙","conversation":5,"task":10,"session":"qa","online":true,"phase":"Completed"},
            {"bot_id":1,"name":"甲","conversation":6,"task":10,"session":"dev","online":true,"phase":"PendingApproval"},
            {"bot_id":3,"name":"丙","conversation":5,"task":0,"online":true,"phase":"Idle"},
            {"bot_id":4,"name":"丁","conversation":5,"task":0,"online":false,"phase":"Idle"},
            {"bot_id":5,"name":"戊","conversation":5,"task":11,"session":"qa","online":true,"phase":"Queued"}
        ]);
        let (status, rows) = present(items(&data));
        assert_eq!(status, "在线 2 · 忙碌 1 · 待审批 1 · 离线 1");
        assert_eq!(
            rows.iter()
                .map(|r| (r.conversation, r.task))
                .collect::<Vec<_>>(),
            [(6, 10), (5, 10), (5, 11), (5, 0), (5, 0)]
        );
        assert_eq!(
            rows[1].title,
            "#10 · 已完成 1/2\n执行中 · 甲 · 在线 · dev\n已完成 · 乙 · 在线 · qa"
        );
        assert_eq!(rows[4].title, "暂无任务 · 丁 · 离线");
    }
}
