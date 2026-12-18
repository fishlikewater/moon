import { useEffect, useState, type ReactNode } from "react";
import { NavLink, useLocation, useNavigate } from "react-router-dom";
import type { Agent, Room, RoomOverview } from "@moon/shared";
import { api, errorMessage } from "../../api/client";
import { AgentAvatar } from "../AgentAvatar";
import { RoomStatusBadge } from "../RoomStatusBadge";
import { loadSidebarAgents, NAV_SUMMARY_REFRESH_MS, type NavSummary } from "../../useNavSummary";
import { DirectChatPickerDialog } from "./DirectChatPickerDialog";
import {
  readSidebarDirectsCollapsed,
  SHELL_NAV_ITEMS,
  writeSidebarDirectsCollapsed,
  activeSection,
  type ShellNavItem,
  type ShellSection,
} from "./shellNav";

/** 侧栏直聊条目：一条直聊对应唯一智能体。 */
export interface DirectChatEntry {
  roomId: number;
  agentId: number;
  agentName: string;
  lastActivityAt: number | null;
}

interface AppSidebarProps {
  brand: ReactNode;
  summary: NavSummary;
  collapsed?: boolean;
  variant?: "desktop" | "drawer";
  onToggleCollapsed?: () => void;
  onNavigate?: () => void;
  onClose?: () => void;
  /** 直聊条目；不传时组件自行拉取（测试可注入以跳过网络）。 */
  directChats?: readonly DirectChatEntry[];
  /** 直聊状态概览；与 directChats 一起注入时跳过网络。 */
  directOverviews?: Readonly<Record<number, RoomOverview>>;
}

/** 直聊房间 + 智能体列表 → 侧栏条目；成员缺失的直聊不展示。 */
export function buildDirectChatEntries(
  rooms: readonly Room[],
  agents: readonly Agent[],
): DirectChatEntry[] {
  const byId = new Map(agents.map((agent) => [agent.id, agent]));
  const entries: DirectChatEntry[] = [];
  for (const room of rooms) {
    const agentId = room.memberIds[0];
    const agent = agentId === undefined ? undefined : byId.get(agentId);
    if (agentId === undefined || agent === undefined) {
      continue;
    }
    entries.push({
      roomId: room.id,
      agentId,
      agentName: agent.name,
      lastActivityAt: room.lastActivityAt,
    });
  }
  return entries.sort(
    (left, right) => (right.lastActivityAt ?? 0) - (left.lastActivityAt ?? 0),
  );
}

/** 相对时间：近一周内用相对表达，更早显示日期。 */
export function formatRelativeTime(
  ms: number | null,
  now = Date.now(),
): string {
  if (ms === null) {
    return "暂无消息";
  }
  const diff = Math.max(0, now - ms);
  const minute = 60_000;
  const hour = 60 * minute;
  const day = 24 * hour;
  if (diff < minute) {
    return "刚刚";
  }
  if (diff < hour) {
    return `${Math.floor(diff / minute)} 分钟前`;
  }
  if (diff < day) {
    return `${Math.floor(diff / hour)} 小时前`;
  }
  if (diff < 7 * day) {
    return `${Math.floor(diff / day)} 天前`;
  }
  return new Date(ms).toLocaleDateString("zh-CN");
}

/** 侧栏直聊数据：房间与智能体列表成功才算加载完成；活跃运行或概览失败时保留上一次。 */
interface DirectChatData {
  agents: Agent[];
  rooms: Room[];
  activeRoomIds: Set<number> | null;
  overviews: Record<number, RoomOverview> | null;
}

async function loadDirectChatData(): Promise<DirectChatData> {
  const [agents, rooms, activeRuns, overviews] = await Promise.all([
    loadSidebarAgents(),
    api.rooms.list("direct"),
    api.runs.active().catch(() => null),
    api.rooms.overview("direct").catch(() => null),
  ]);
  return {
    agents,
    rooms,
    activeRoomIds:
      activeRuns === null
        ? null
        : new Set(activeRuns.map((run) => run.roomId)),
    overviews:
      overviews === null
        ? null
        : Object.fromEntries(overviews.map((item) => [item.room.id, item])),
  };
}

function AgentsIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2" />
      <circle cx="9" cy="7" r="4" />
      <path d="M22 21v-2a4 4 0 0 0-3-3.87" />
      <path d="M16 3.13a4 4 0 0 1 0 7.75" />
    </svg>
  );
}

function RoomsIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M21 15a2 2 0 0 1-2 2H8l-4 3.5V5a2 2 0 0 1 2-2h13a2 2 0 0 1 2 2Z" />
      <path d="M8 9h8" />
      <path d="M8 13h5" />
    </svg>
  );
}

function TasksIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <rect x="5" y="4" width="14" height="17" rx="2" />
      <path d="M9 4a3 3 0 0 1 6 0" />
      <path d="M9 11h6" />
      <path d="M9 15h4" />
    </svg>
  );
}

function SessionsIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <rect x="3" y="4" width="18" height="16" rx="2" />
      <path d="m7 9 3 3-3 3" />
      <path d="M13 15h4" />
    </svg>
  );
}

function UsageIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M4 20V10" />
      <path d="M10 20V4" />
      <path d="M16 20v-7" />
      <path d="M22 20V8" />
    </svg>
  );
}

function ModelsIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M12 3 3 7.5 12 12l9-4.5L12 3Z" />
      <path d="m3 12 9 4.5L21 12" />
      <path d="m3 16.5 9 4.5 9-4.5" />
    </svg>
  );
}

function HarnessesIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M9 2v6" />
      <path d="M15 2v6" />
      <path d="M6 8h12v3a6 6 0 0 1-12 0V8Z" />
      <path d="M12 17v5" />
    </svg>
  );
}

function SectionIcon({ section }: { section: ShellSection }) {
  if (section === "inbox" || section === "workflows") {
    return (
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8"
        strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d={section === "inbox"
          ? "M3 13 6 5h12l3 8v6H3zM3 13h5l2 3h4l2-3h5"
          : "M3 3h6v6H3zM15 15h6v6h-6zM6 9v6q0 3 3 3h6M15 6h6m-3-3v6"} />
      </svg>
    );
  }
  if (section === "models") {
    return <ModelsIcon />;
  }
  if (section === "harnesses") {
    return <HarnessesIcon />;
  }
  if (section === "rooms") {
    return <RoomsIcon />;
  }
  if (section === "tasks") {
    return <TasksIcon />;
  }
  if (section === "sessions") {
    return <SessionsIcon />;
  }
  if (section === "usage") {
    return <UsageIcon />;
  }
  if (section === "settings") {
    return <SettingsIcon />;
  }
  return <AgentsIcon />;
}

function SettingsIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 15a1.7 1.7 0 0 0 .34 1.87l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06A1.7 1.7 0 0 0 15 19.4a1.7 1.7 0 0 0-1 .6 1.7 1.7 0 0 0-.4 1.1V21a2 2 0 1 1-4 0v-.09A1.7 1.7 0 0 0 8.6 19.4a1.7 1.7 0 0 0-1.87.34l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06A1.7 1.7 0 0 0 4.6 15a1.7 1.7 0 0 0-.6-1 1.7 1.7 0 0 0-1.1-.4H3a2 2 0 1 1 0-4h.09A1.7 1.7 0 0 0 4.6 8.6a1.7 1.7 0 0 0-.34-1.87l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.7 1.7 0 0 0 9 4.6a1.7 1.7 0 0 0 1-.6 1.7 1.7 0 0 0 .4-1.1V3a2 2 0 1 1 4 0v.09A1.7 1.7 0 0 0 15.4 4.6a1.7 1.7 0 0 0 1.87-.34l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06A1.7 1.7 0 0 0 19.4 9c.14.36.35.7.6 1 .3.27.68.41 1.1.4H21a2 2 0 1 1 0 4h-.09a1.7 1.7 0 0 0-1.51.6Z" />
    </svg>
  );
}

function CollapseIcon({ collapsed }: { collapsed: boolean }) {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      {collapsed ? <path d="M9 6l6 6-6 6" /> : <path d="M15 6l-6 6 6 6" />}
    </svg>
  );
}

function CloseIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M6 6l12 12" />
      <path d="M18 6L6 18" />
    </svg>
  );
}

function countFor(section: ShellSection, summary: NavSummary): number | null {
  if (section === "inbox") {
    return summary.inboxNeedsYou;
  }
  if (section === "agents") {
    return summary.agentCount;
  }
  if (section === "rooms") {
    return summary.roomCount;
  }
  return null;
}

type NavigationProps = Pick<AppSidebarProps, "summary" | "onNavigate" | "collapsed">;

function NavigationLinks({ group, summary, onNavigate, collapsed }: NavigationProps & {
  group?: ShellNavItem["group"];
}) {
  return SHELL_NAV_ITEMS.filter((item) => !group || item.group === group).map((item) => {
    const count = countFor(item.section, summary);
    const showsCount =
      item.section === "agents" ||
      item.section === "rooms" ||
      item.section === "inbox";
    return (
      <NavLink
        key={item.section}
        to={item.to}
        onClick={onNavigate}
        aria-label={collapsed ? item.label : undefined}
        title={collapsed ? item.label : undefined}
        className={({ isActive }) =>
          isActive ? "app-nav-link active" : "app-nav-link"
        }
      >
        <SectionIcon section={item.section} />
        <span className="app-nav-label">{item.label}</span>
        {showsCount && (
          <span
            className="app-nav-count"
            aria-label={count === null ? "数量不可用" : `${count} 项`}
          >
            {count === null
              ? "—"
              : item.section === "inbox" && count > 99
                ? "99+"
                : count}
          </span>
        )}
      </NavLink>
    );
  });
}

function NavigationGroup({ group, ...props }: NavigationProps & {
  group: "history" | "connections";
}) {
  const { pathname } = useLocation();
  const section = activeSection(pathname);
  const active = SHELL_NAV_ITEMS.some((item) => item.section === section && item.group === group);
  const [open, setOpen] = useState(active);
  useEffect(() => {
    if (active) setOpen(true);
  }, [active, pathname]);
  return (
    <div className="app-nav-group">
      <button type="button" className={active && !open ? "app-nav-link active" : "app-nav-link"}
        aria-expanded={open} onClick={() => setOpen(!open)}>
        <SectionIcon section={group === "history" ? "workflows" : "harnesses"} />
        <span className="app-nav-label">{group === "history" ? "自动化与记录" : "模型与接入"}</span>
        <span className="app-nav-caret" aria-hidden="true">{open ? "▾" : "▸"}</span>
      </button>
      {open && <NavigationLinks group={group} {...props} />}
    </div>
  );
}

/**
 * 左侧导航栏：品牌、主导航、最近房间与折叠/关闭入口。
 *
 * 抽屉模式只改变容器类名与关闭入口，导航内容与桌面侧栏共用同一份结构。
 */
export function AppSidebar({
  brand,
  summary,
  collapsed = false,
  variant = "desktop",
  onToggleCollapsed,
  onNavigate,
  onClose,
  directChats,
  directOverviews,
}: AppSidebarProps) {
  const drawer = variant === "drawer";
  const recentEmpty =
    summary.roomCount === 0
      ? "还没有房间"
      : summary.roomCount === null
        ? "房间数据不可用"
        : "暂无最近房间";

  const location = useLocation();
  const navigate = useNavigate();
  const [agents, setAgents] = useState<Agent[]>([]);
  const [fetchedDirects, setFetchedDirects] = useState<Room[]>([]);
  const [directsCollapsed, setDirectsCollapsed] = useState(() =>
    readSidebarDirectsCollapsed(),
  );
  const [pickerOpen, setPickerOpen] = useState(false);
  const [pickerBusy, setPickerBusy] = useState(false);
  const [pickerError, setPickerError] = useState<string | null>(null);
  const [agentsLoading, setAgentsLoading] = useState(true);
  const [agentsError, setAgentsError] = useState<string | null>(null);
  const [activeDirectRoomIds, setActiveDirectRoomIds] = useState<Set<number>>(
    () => new Set(),
  );
  const [directOverviewState, setDirectOverviewState] = useState<
    Record<number, RoomOverview>
  >({});
  const [now, setNow] = useState(() => Date.now());

  // 路由变化后刷新：新建直聊、发送消息都会更新最近活动时间与运行点。
  useEffect(() => {
    let cancelled = false;
    let sequence = 0;
    const refresh = async () => {
      if (directChats !== undefined) return;
      const request = ++sequence;
      try {
        const data = await loadDirectChatData();
        if (cancelled || request !== sequence) return;
        setAgents(data.agents);
        setFetchedDirects(data.rooms);
        if (data.overviews !== null) setDirectOverviewState(data.overviews);
        if (data.activeRoomIds !== null) setActiveDirectRoomIds(data.activeRoomIds);
        setAgentsError(null);
      } catch (cause) {
        if (!cancelled && request === sequence) setAgentsError(errorMessage(cause));
      } finally {
        if (!cancelled && request === sequence) setAgentsLoading(false);
      }
    };
    void refresh();
    const timer = window.setInterval(() => {
      setNow(Date.now());
      void refresh();
    }, NAV_SUMMARY_REFRESH_MS);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [location.pathname, directChats]);

  const entries =
    directChats ?? buildDirectChatEntries(fetchedDirects, agents);
  const directOverviewMap = directOverviews ?? directOverviewState;

  const existingAgentIds = new Set(
    fetchedDirects
      .map((room) => room.memberIds[0])
      .filter((id): id is number => id !== undefined),
  );

  const toggleDirects = () => {
    const next = !directsCollapsed;
    setDirectsCollapsed(next);
    writeSidebarDirectsCollapsed(next);
  };

  const startDirectChat = async (agentId: number) => {
    if (pickerBusy) {
      return;
    }
    setPickerBusy(true);
    setPickerError(null);
    try {
      // 幂等接口：已有直聊时返回原房间，不会重复创建。
      const room = await api.agents.directChat.create(agentId);
      setPickerOpen(false);
      navigate(`/chat/room/${room.id}`);
      onNavigate?.();
    } catch (cause) {
      setPickerError(errorMessage(cause));
    } finally {
      setPickerBusy(false);
    }
  };

  return (
    <aside
      id="app-sidebar"
      className={`app-sidebar${collapsed && !drawer ? " is-collapsed" : ""}${
        drawer ? " is-drawer" : ""
      }`}
      aria-label={drawer ? "导航抽屉" : "主导航侧栏"}
    >
      <div className="app-sidebar-brand" data-tauri-drag-region="deep">
        <div className="app-sidebar-brand-slot">{brand}</div>
        {drawer ? (
          <button
            type="button"
            className="app-sidebar-icon-button"
            aria-label="关闭导航"
            title="关闭导航"
            onClick={onClose}
          >
            <CloseIcon />
          </button>
        ) : (
          <button
            type="button"
            className="app-sidebar-icon-button"
            aria-label={collapsed ? "展开侧栏" : "折叠侧栏"}
            aria-pressed={collapsed}
            title={collapsed ? "展开侧栏" : "折叠侧栏"}
            onClick={onToggleCollapsed}
          >
            <CollapseIcon collapsed={collapsed} />
          </button>
        )}
      </div>

      <nav className="app-sidebar-nav" aria-label="主导航">
        <NavigationLinks group={collapsed ? undefined : "main"} summary={summary}
          collapsed={collapsed} onNavigate={onNavigate} />
      </nav>

      {!collapsed && (
        <div className="app-sidebar-scroll">
          <div className="app-sidebar-recent">
            <p className="app-sidebar-section-title">最近房间</p>
            {summary.recentRooms.length === 0 ? (
              <p className="app-sidebar-empty">{recentEmpty}</p>
            ) : (
              <ul className="app-sidebar-recent-list">
                {summary.recentRooms.map((room) => (
                  <li key={room.id}>
                    <NavLink
                      to={`/rooms/${room.id}`}
                      className="app-sidebar-recent-link"
                      onClick={onNavigate}
                      title={room.workspaceDir}
                    >
                      <span aria-hidden="true">#</span>
                      <span className="app-sidebar-recent-name">{room.name}</span>
                      {summary.roomOverviews[room.id] !== undefined && (
                        <RoomStatusBadge
                          status={summary.roomOverviews[room.id].status}
                          unreadCount={summary.roomOverviews[room.id].unreadCount}
                        />
                      )}
                      <span className="app-sidebar-recent-meta">
                        {room.memberIds.length} 人
                      </span>
                    </NavLink>
                  </li>
                ))}
              </ul>
            )}
          </div>
          <div className="app-sidebar-direct">
            <div className="app-sidebar-section-head">
              <button
                type="button"
                className="app-sidebar-section-toggle"
                aria-expanded={!directsCollapsed}
                onClick={toggleDirects}
              >
                <span className="app-sidebar-section-caret" aria-hidden="true">
                  {directsCollapsed ? "▸" : "▾"}
                </span>
                直聊
              </button>
              <button
                type="button"
                className="app-sidebar-icon-button app-sidebar-direct-add"
                aria-label="发起直聊"
                title="发起直聊"
                aria-expanded={pickerOpen}
                onClick={() => {
                  setPickerError(null);
                  setPickerOpen((open) => !open);
                }}
              >
                ✎
              </button>
            </div>

            {!directsCollapsed &&
              (entries.length === 0 ? (
                <p className="app-sidebar-empty">点 ✎ 选择智能体开始对话</p>
              ) : (
                <ul className="app-sidebar-direct-list">
                  {entries.map((entry) => {
                    const overview = directOverviewMap[entry.roomId];
                    return (
                      <li key={entry.roomId}>
                        <NavLink
                          to={`/chat/room/${entry.roomId}`}
                          className="app-sidebar-direct-link"
                          onClick={onNavigate}
                          title={`与 ${entry.agentName} 对话`}
                        >
                          <AgentAvatar
                            id={entry.agentId}
                            name={entry.agentName}
                            size="sm"
                          />
                          <span className="app-sidebar-direct-body">
                            <span className="app-sidebar-direct-name">
                              {entry.agentName}
                            </span>
                            <span className="app-sidebar-direct-meta">
                              {formatRelativeTime(entry.lastActivityAt, now)}
                            </span>
                          </span>
                          {overview !== undefined && (
                            <RoomStatusBadge
                              status={overview.status}
                              unreadCount={overview.unreadCount}
                            />
                          )}
                          {activeDirectRoomIds.has(entry.roomId) && (
                            <span
                              className="live-dot app-sidebar-direct-dot"
                              title="正在运行"
                              aria-label="正在运行"
                            />
                          )}
                        </NavLink>
                      </li>
                    );
                  })}
                </ul>
              ))}

            {pickerOpen && (
              <DirectChatPickerDialog
                agents={agents}
                loading={agentsLoading}
                loadError={agentsError}
                existingAgentIds={existingAgentIds}
                busy={pickerBusy}
                error={pickerError}
                onPick={(agentId) => void startDirectChat(agentId)}
                onClose={() => setPickerOpen(false)}
              />
            )}
          </div>
          <nav className="app-sidebar-secondary" aria-label="更多功能">
            <NavigationGroup group="history" summary={summary} onNavigate={onNavigate} />
            <NavigationGroup group="connections" summary={summary} onNavigate={onNavigate} />
          </nav>
        </div>
      )}
      {!collapsed && (
        <div className="app-sidebar-footer">
          <NavigationLinks group="footer" summary={summary} onNavigate={onNavigate} />
        </div>
      )}
    </aside>
  );
}
