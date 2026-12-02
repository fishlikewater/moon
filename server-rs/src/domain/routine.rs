//! 成员级例行任务：cron 表达式解析、下一次触发时间与持久化契约。
//!
//! cron 只支持标准 5 段子集：分、时、日、月、周；字段可用 `*`、单值、
//! `a-b`、`a,b`、`*/n`、`a-b/n`。周字段 0 表示周日。日与周同时受限时
//! 按 Vixie cron 的 OR 语义匹配；时区按调用方传入的固定偏移解释，不处理
//! 运行中的 DST 跳变。

use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, TimeZone, Timelike};

/// 进程当前本地时区偏移；cron 按此偏移解释（不处理 DST 跳变）。
pub fn local_offset() -> FixedOffset {
    use chrono::Offset;
    chrono::Local::now().offset().fix()
}

/// 例行任务最近一次调度的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRoutineStatus {
    Triggered,
    SkippedPaused,
    SkippedBusy,
    Failed,
}

impl AgentRoutineStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Triggered => "triggered",
            Self::SkippedPaused => "skipped_paused",
            Self::SkippedBusy => "skipped_busy",
            Self::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "triggered" => Some(Self::Triggered),
            "skipped_paused" => Some(Self::SkippedPaused),
            "skipped_busy" => Some(Self::SkippedBusy),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// 例行任务；`room_id` 固定指向该智能体的直聊房间。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRoutine {
    pub id: i64,
    pub agent_id: i64,
    pub room_id: i64,
    pub name: String,
    pub cron: String,
    pub prompt: String,
    pub enabled: bool,
    pub last_triggered_at: Option<i64>,
    pub last_status: Option<AgentRoutineStatus>,
    pub last_error: Option<String>,
    /// 下一次到期时间（epoch 毫秒）；仅当 `enabled` 时参与扫描。
    pub next_run_at: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 已解析的 cron 位图；字段范围在解析时校验。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronSchedule {
    minutes: [bool; 60],
    hours: [bool; 24],
    days: [bool; 32],
    months: [bool; 13],
    weekdays: [bool; 7],
    day_restricted: bool,
    weekday_restricted: bool,
}

impl CronSchedule {
    /// 解析 5 段 cron；错误信息面向接口调用方，保持中文可读。
    pub fn parse(expr: &str) -> Result<Self, String> {
        let fields: Vec<&str> = expr.split_whitespace().collect();
        if fields.len() != 5 {
            return Err("cron 必须是 5 段：分 时 日 月 周".to_string());
        }

        let (minutes, _) = parse_field(fields[0], 0, 59, "分")?;
        let (hours, _) = parse_field(fields[1], 0, 23, "时")?;
        let (days, day_restricted) = parse_field(fields[2], 1, 31, "日")?;
        let (months, _) = parse_field(fields[3], 1, 12, "月")?;
        let (weekdays, weekday_restricted) = parse_field(fields[4], 0, 6, "周")?;

        Ok(Self {
            minutes: to_array(minutes),
            hours: to_array(hours),
            days: to_array(days),
            months: to_array(months),
            weekdays: to_array(weekdays),
            day_restricted,
            weekday_restricted,
        })
    }

    /// 从 `after_ms` 的下一分钟开始，按固定偏移寻找下一次匹配时间。
    ///
    /// 最多搜索约 5 年；永不匹配的表达式（如 2 月 30 日）返回 `None`。
    pub fn next_after(&self, after_ms: i64, offset: FixedOffset) -> Option<i64> {
        let start = DateTime::from_timestamp_millis(after_ms)?.with_timezone(&offset);
        let start = start.naive_local();
        let mut date = start.date();
        let mut first_day = true;
        let mut first_minute = start.hour() as usize * 60 + start.minute() as usize + 1;

        for _ in 0..=(5 * 366) {
            if self.matches_date(date) {
                let from = if first_day { first_minute } else { 0 };
                for minute in from..(24 * 60) {
                    if self.hours[minute / 60] && self.minutes[minute % 60] {
                        let naive = date.and_hms_opt((minute / 60) as u32, (minute % 60) as u32, 0)?;
                        return offset
                            .from_local_datetime(&naive)
                            .single()
                            .map(|value| value.timestamp_millis());
                    }
                }
            }
            date = date.succ_opt()?;
            first_day = false;
            first_minute = 0;
        }
        None
    }

    fn matches_date(&self, date: NaiveDate) -> bool {
        if !self.months[date.month() as usize] {
            return false;
        }
        let day = self.days[date.day() as usize];
        let weekday = self.weekdays[date.weekday().num_days_from_sunday() as usize];
        if self.day_restricted && self.weekday_restricted {
            day || weekday
        } else {
            day && weekday
        }
    }
}

fn parse_field(
    segment: &str,
    min: u32,
    max: u32,
    label: &str,
) -> Result<(Vec<bool>, bool), String> {
    if segment.is_empty() {
        return Err(format!("cron {label}字段不能为空"));
    }
    // Vixie cron 的 wildcard 判定只看字段首字符；`*/n` 仍视为通配。
    let wildcard = segment.starts_with('*');
    let mut bits = vec![false; (max + 1) as usize];

    for part in segment.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err(format!("cron {label}字段包含空项"));
        }
        let (range, step) = match part.split_once('/') {
            Some((range, step_text)) => {
                let step = step_text
                    .parse::<u32>()
                    .map_err(|_| format!("cron {label}字段步长非法：{step_text}"))?;
                if step == 0 {
                    return Err(format!("cron {label}字段步长必须大于 0"));
                }
                // 步长上限为字段跨度，防止后续 current += step 溢出或语义歧义。
                if step > max - min + 1 {
                    return Err(format!("cron {label}字段步长超出范围：{step}"));
                }
                (range, step)
            }
            None => (part, 1),
        };

        let (start, end) = if range == "*" {
            (min, max)
        } else if let Some((start_text, end_text)) = range.split_once('-') {
            let start = parse_value(start_text, min, max, label)?;
            let end = parse_value(end_text, min, max, label)?;
            if start > end {
                return Err(format!("cron {label}字段范围起点大于终点：{range}"));
            }
            (start, end)
        } else {
            let value = parse_value(range, min, max, label)?;
            if part.contains('/') {
                (value, max)
            } else {
                (value, value)
            }
        };

        let mut current = start;
        while current <= end {
            bits[current as usize] = true;
            current += step;
        }
    }

    Ok((bits, !wildcard))
}

fn parse_value(text: &str, min: u32, max: u32, label: &str) -> Result<u32, String> {
    let value = text
        .parse::<u32>()
        .map_err(|_| format!("cron {label}字段非法：{text}"))?;
    if value < min || value > max {
        return Err(format!("cron {label}字段超出范围 {min}-{max}：{text}"));
    }
    Ok(value)
}

fn to_array<const N: usize>(values: Vec<bool>) -> [bool; N] {
    let mut array = [false; N];
    for (index, value) in values.into_iter().enumerate().take(N) {
        array[index] = value;
    }
    array
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offset() -> FixedOffset {
        FixedOffset::east_opt(8 * 3600).expect("+08:00")
    }

    fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> i64 {
        offset()
            .with_ymd_and_hms(year, month, day, hour, minute, 0)
            .single()
            .expect("valid local time")
            .timestamp_millis()
    }

    fn next(expr: &str, after_ms: i64) -> i64 {
        CronSchedule::parse(expr)
            .expect("valid cron")
            .next_after(after_ms, offset())
            .expect("next run")
    }

    #[test]
    fn every_fifteen_minutes_rounds_to_next_quarter() {
        assert_eq!(next("*/15 * * * *", at(2026, 12, 2, 9, 7)), at(2026, 12, 2, 9, 15));
        assert_eq!(next("*/15 * * * *", at(2026, 12, 2, 9, 15)), at(2026, 12, 2, 9, 30));
    }

    #[test]
    fn weekday_schedule_skips_weekend() {
        // 2026-12-04 是周五，2026-12-05 是周六。
        assert_eq!(next("0 9 * * 1-5", at(2026, 12, 4, 10, 0)), at(2026, 12, 7, 9, 0));
        assert_eq!(next("0 9 * * 1-5", at(2026, 12, 3, 8, 0)), at(2026, 12, 3, 9, 0));
    }

    #[test]
    fn monthly_schedule_crosses_month() {
        assert_eq!(next("0 0 1 * *", at(2026, 12, 2, 9, 0)), at(2027, 1, 1, 0, 0));
    }

    #[test]
    fn leap_day_schedule_finds_next_leap_year() {
        assert_eq!(next("0 0 29 2 *", at(2026, 3, 1, 0, 0)), at(2028, 2, 29, 0, 0));
    }

    #[test]
    fn day_and_weekday_use_or_semantics() {
        // 每月 13 日或每周五 0 点；2026-12-04 是周五，12-13 是周日。
        assert_eq!(next("0 0 13 * 5", at(2026, 12, 2, 0, 0)), at(2026, 12, 4, 0, 0));
        assert_eq!(next("0 0 13 * 5", at(2026, 12, 7, 0, 0)), at(2026, 12, 11, 0, 0));
    }

    #[test]
    fn invalid_fields_are_rejected() {
        for expr in [
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "* * 32 * *",
            "* * * 13 *",
            "* * * * 7",
            "*/0 * * * *",
            "1-2/4294967295 * * * *",
            "*/4294967295 * * * *",
            "5-1 * * * *",
            "* * * *",
            "* * * * * *",
            "a * * * *",
            "1,,2 * * * *",
        ] {
            assert!(CronSchedule::parse(expr).is_err(), "should reject: {expr}");
        }
    }

    #[test]
    fn list_and_range_steps_are_supported() {
        assert_eq!(next("5,35 * * * *", at(2026, 12, 2, 9, 6)), at(2026, 12, 2, 9, 35));
        assert_eq!(next("10-20/5 * * * *", at(2026, 12, 2, 9, 0)), at(2026, 12, 2, 9, 10));
        assert_eq!(next("0 9-17/4 * * *", at(2026, 12, 2, 10, 0)), at(2026, 12, 2, 13, 0));
    }

    #[test]
    fn maximum_field_steps_are_accepted_and_larger_rejected() {
        for expr in ["*/60 * * * *", "0 */24 * * *", "* * * * */7"] {
            assert!(CronSchedule::parse(expr).is_ok(), "应接受边界步长：{expr}");
        }
        for expr in ["*/61 * * * *", "0 */25 * * *", "* * * * */8"] {
            assert!(CronSchedule::parse(expr).is_err(), "应拒绝超界步长：{expr}");
        }
    }
}
