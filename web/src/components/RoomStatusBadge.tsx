import type { RoomStatus } from "@moon/shared";

export interface RoomStatusBadgeProps {
  status: RoomStatus;
  unreadCount: number;
}

/**
 * 侧栏与房间列表共用的状态徽标。
 *
 * 只渲染服务端给出的状态；`idle` 不显示，未读用数字徽标表示。
 */
export function RoomStatusBadge({
  status,
  unreadCount,
}: RoomStatusBadgeProps) {
  if (status === "needs_you") {
    return (
      <span className="room-status-badge room-status-badge--needs-you">
        需要你
      </span>
    );
  }
  if (status === "failed") {
    return <span className="room-status-badge room-status-badge--failed">失败</span>;
  }
  if (status === "running") {
    return (
      <span className="room-status-badge room-status-badge--running">
        进行中
      </span>
    );
  }
  if (status === "unread" && unreadCount > 0) {
    return (
      <span
        className="room-status-badge room-status-badge--unread"
        aria-label={`未读 ${unreadCount}`}
      >
        {unreadCount}
      </span>
    );
  }
  return null;
}
