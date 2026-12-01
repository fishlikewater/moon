import type { Agent, Room } from "@moon/shared";

const PERMISSION_MODE_LABELS: Record<Room["permissionMode"], string> = {
  plan: "计划模式",
  auto: "自主模式",
  full: "完全访问",
};

const PERMISSION_MODE_HINTS: Record<Room["permissionMode"], string> = {
  plan: "只读规划，不写文件",
  auto: "可读写，危险操作受拦截",
  full: "无审批、无沙箱",
};

interface DirectChatSideFactsProps {
  agent: Agent;
  room: Room;
  connected: boolean;
  runningCount: number;
  permissionSaving: boolean;
  onChangePermission: (mode: Room["permissionMode"]) => void;
}

/** 右侧抽屉内容：连接、运行、harness/模型、沙盒与权限；动作入口在 rail。 */
export function DirectSideFacts({
  agent,
  room,
  connected,
  runningCount,
  permissionSaving,
  onChangePermission,
}: DirectChatSideFactsProps) {
  const model = agent.modelConfig?.model ?? "默认";
  const reasoning = agent.modelConfig?.reasoningLevel;
  return (
    <>
      <section className="room-side-section">
        <header className="room-side-head">
          <h2>对话状态</h2>
          <span className={connected ? "live on" : "live off"}>
            {connected ? "实时已连接" : "重连中…"}
          </span>
        </header>
        <dl className="room-side-facts">
          <div>
            <dt>运行中</dt>
            <dd>{runningCount > 0 ? `${runningCount} 个` : "空闲"}</dd>
          </div>
          <div>
            <dt>Harness</dt>
            <dd>
              <span className="badge badge-harness">{agent.harness}</span>
            </dd>
          </div>
          <div>
            <dt>模型</dt>
            <dd>
              <span className="chip chip-mono">
                {model}
                {typeof reasoning === "string" && reasoning.trim() !== ""
                  ? ` · ${reasoning}`
                  : ""}
              </span>
            </dd>
          </div>
          <div>
            <dt>沙盒</dt>
            <dd>
              <span className="room-side-path" title={room.workspaceDir}>
                {room.workspaceDir}
              </span>
            </dd>
          </div>
        </dl>
      </section>

      <section className="room-side-section">
        <header className="room-side-head">
          <h2>权限</h2>
        </header>
        <dl className="room-side-facts">
          <div>
            <dt>权限模式</dt>
            <dd>
              <select
                className="room-side-select"
                aria-label="直聊权限模式"
                value={room.permissionMode}
                disabled={permissionSaving}
                onChange={(event) => {
                  onChangePermission(
                    event.target.value as Room["permissionMode"],
                  );
                }}
              >
                {(["plan", "auto", "full"] as const).map((mode) => (
                  <option key={mode} value={mode}>
                    {PERMISSION_MODE_LABELS[mode]}
                  </option>
                ))}
              </select>
              <span className="room-side-note">
                {permissionSaving
                  ? "保存中…"
                  : PERMISSION_MODE_HINTS[room.permissionMode]}
              </span>
            </dd>
          </div>
        </dl>
      </section>
    </>
  );
}
