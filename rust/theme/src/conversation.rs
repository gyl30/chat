use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime};

pub fn timestamp(millis: i64) -> String {
    let Some(time) = DateTime::from_timestamp_millis(millis).filter(|_| millis > 0) else {
        return String::new();
    };
    label(
        time.with_timezone(&Local).naive_local(),
        Local::now().date_naive(),
    )
}

fn label(time: NaiveDateTime, today: NaiveDate) -> String {
    let date = time.date();
    match (today - date).num_days() {
        0 => time.format("%H:%M").to_string(),
        1..=6 => [
            "星期一",
            "星期二",
            "星期三",
            "星期四",
            "星期五",
            "星期六",
            "星期日",
        ][date.weekday().num_days_from_monday() as usize]
            .to_owned(),
        _ if date.year() == today.year() => date.format("%-m/%-d").to_string(),
        _ => date.format("%Y/%-m/%-d").to_string(),
    }
}

pub fn unread_label(count: i64, marked: bool) -> String {
    match count {
        100.. => "99+".into(),
        1..=99 => count.to_string(),
        _ if marked => "•".into(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_dates_use_local_calendar_days() {
        let today = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let at = |day: NaiveDate| label(day.and_hms_opt(9, 7, 0).unwrap(), today);
        assert_eq!(at(today), "09:07");
        assert_eq!(at(today - chrono::Days::new(1)), "星期日");
        assert_eq!(at(today - chrono::Days::new(6)), "星期二");
        assert_eq!(at(today - chrono::Days::new(7)), "2025/12/29");
        assert_eq!(at(today + chrono::Days::new(1)), "1/6");
        assert_eq!(at(today.with_month(2).unwrap()), "2/5");
        assert_eq!(timestamp(0), "");
    }

    #[test]
    fn unread_count_takes_priority_over_manual_mark() {
        assert_eq!(unread_label(0, false), "");
        assert_eq!(unread_label(0, true), "•");
        assert_eq!(unread_label(99, true), "99");
        assert_eq!(unread_label(100, false), "99+");
    }
}
