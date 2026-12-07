//! 首次使用引导：完成度计数与示例房间入口。

use std::sync::Arc;

use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::onboarding::OnboardingStatus;
use crate::domain::room::Room;
use crate::error::AppResult;
use crate::services::rooms::RoomService;

#[derive(Clone)]
pub struct OnboardingService {
    db: Db,
    rooms: Arc<RoomService>,
}

impl OnboardingService {
    pub fn new(db: Db, rooms: Arc<RoomService>) -> Self {
        Self { db, rooms }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    /// 四步完成度：只统计用户可感知的事实，内置主持人与直聊不参与。
    pub async fn status(&self) -> AppResult<OnboardingStatus> {
        let row = sqlx::query_as::<_, StatusRow>(
            "SELECT
               (SELECT COUNT(*) FROM api_providers) AS providers,
               (SELECT COUNT(*) FROM agents WHERE builtin_role IS NULL) AS agents,
               (SELECT COUNT(*) FROM rooms
                 WHERE room_type = 'group' AND archived_at IS NULL) AS rooms,
               (SELECT COUNT(*) FROM messages m
                  JOIN rooms r ON r.id = m.room_id
                 WHERE m.sender_type = 'user'
                   AND m.deleted_at IS NULL
                   AND r.room_type = 'group'
                   AND r.archived_at IS NULL) AS user_messages,
               (SELECT id FROM rooms
                 WHERE room_type = 'group' AND archived_at IS NULL
                 ORDER BY id
                 LIMIT 1) AS first_room_id",
        )
        .fetch_one(self.pool())
        .await?;

        Ok(OnboardingStatus {
            providers: row.providers,
            agents: row.agents,
            rooms: row.rooms,
            user_messages: row.user_messages,
            first_room_id: row.first_room_id,
        })
    }

    /// 创建或复用示例房间；房间本身由 `RoomService` 按普通房间规则维护。
    pub async fn create_sample_room(&self) -> AppResult<Room> {
        self.rooms.ensure_sample_room().await
    }
}

#[derive(sqlx::FromRow)]
struct StatusRow {
    providers: i64,
    agents: i64,
    rooms: i64,
    user_messages: i64,
    first_room_id: Option<i64>,
}
