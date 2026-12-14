//! 外部接入共用：进程内固定窗口限速与投递幂等头解析。
//!
//! webhook 与工作流触发器共用同一实现，行为与旧内联版本保持一致；
//! 这里不持有任何凭据或网络状态。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::error::{AppError, AppResult};

/// 解析 `X-Moon-Delivery`：缺省不启用幂等；显式空串视为客户端错误。
pub(crate) fn parse_delivery_id(delivery: Option<&str>) -> AppResult<Option<&str>> {
    match delivery.map(str::trim) {
        Some("") => Err(AppError::validation("X-Moon-Delivery 不能为空")),
        Some(value) => Ok(Some(value)),
        None => Ok(None),
    }
}

/// 进程内固定窗口限速器；`check_at` 便于测试注入时间。
pub(crate) struct RateLimiter {
    limit: u32,
    window: Duration,
    state: Mutex<HashMap<i64, Window>>,
}

struct Window {
    started: Instant,
    count: u32,
}

impl RateLimiter {
    pub(crate) fn new(limit: u32, window: Duration) -> Self {
        Self {
            limit,
            window,
            state: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn check(&self, key: i64) -> bool {
        self.check_at(key, Instant::now())
    }

    fn check_at(&self, key: i64, now: Instant) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let window = state.entry(key).or_insert(Window {
            started: now,
            count: 0,
        });
        if now.duration_since(window.started) >= self.window {
            *window = Window {
                started: now,
                count: 0,
            };
        }
        if window.count >= self.limit {
            return false;
        }
        window.count += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limiter_blocks_after_limit() {
        let limiter = RateLimiter::new(2, Duration::from_secs(60));
        let start = Instant::now();
        assert!(limiter.check_at(7, start));
        assert!(limiter.check_at(7, start + Duration::from_secs(1)));
        assert!(!limiter.check_at(7, start + Duration::from_secs(2)));
        // 其他 webhook 不受影响；窗口过期后同一 webhook 重新计数。
        assert!(limiter.check_at(8, start + Duration::from_secs(2)));
        assert!(limiter.check_at(7, start + Duration::from_secs(61)));
    }

    #[test]
    fn delivery_header_rejects_blank_and_keeps_trimmed_value() {
        assert_eq!(parse_delivery_id(None).unwrap(), None);
        assert_eq!(parse_delivery_id(Some("  abc ")).unwrap(), Some("abc"));
        assert!(parse_delivery_id(Some("   ")).is_err());
    }
}
