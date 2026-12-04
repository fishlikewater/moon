//! 通知服务：合并、排序与上限由 store 完成，这里只回填最新水位。

use crate::domain::notification::NotificationList;
use crate::error::AppResult;
use crate::store::NotificationStore;

/// 单次轮询最多返回的通知数；前端 15 秒轮询足够覆盖。
const MAX_ITEMS: i64 = 50;

pub struct NotificationService {
    store: NotificationStore,
}

impl NotificationService {
    pub fn new(store: NotificationStore) -> Self {
        Self { store }
    }

    /// 自 `since` 之后的通知；`latestAt` 供前端推进水位。
    pub async fn list(&self, since: i64) -> AppResult<NotificationList> {
        let items = self.store.list_since(since, MAX_ITEMS).await?;
        let latest_at = items.last().map(|item| item.created_at).unwrap_or(since);
        Ok(NotificationList { items, latest_at })
    }
}
