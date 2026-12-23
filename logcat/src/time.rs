//! 日志中的本地时间。

use chrono::{Duration, Local, LocalResult, NaiveDate, NaiveDateTime, TimeZone};
use regex::Captures;

/// 由日志头部的月、日、时、分、秒与毫秒算出时间戳，无效时返回 `None`。
pub fn timestamp(year: i32, captures: &Captures) -> Option<i64> {
    let part = |name: &str| captures[name].parse::<u32>().ok();
    let time = NaiveDate::from_ymd_opt(year, part("month")?, part("day")?)?.and_hms_milli_opt(
        part("hour")?,
        part("minute")?,
        part("second")?,
        part("millis")?,
    )?;
    Some(to_millis(time))
}

/// 夏令时开始时被跳过的时间，按跳过之前的时差换算。
pub fn to_millis(time: NaiveDateTime) -> i64 {
    match Local.from_local_datetime(&time) {
        LocalResult::Single(at) | LocalResult::Ambiguous(at, _) => at.timestamp_millis(),
        LocalResult::None => {
            let before = time - Duration::hours(3);
            Local.from_local_datetime(&before).earliest().map_or(0, |at| (at + Duration::hours(3)).timestamp_millis())
        }
    }
}
