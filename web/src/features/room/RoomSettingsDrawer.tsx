import { useEffect, useMemo, useState, type KeyboardEvent } from "react";
import type { Agent, Room, Source } from "@moon/shared";
import { api, errorMessage, type SourceUpsertInput } from "../../api/client";
import { Dialog } from "../../components/ui/Dialog";
import { GithubSourceForm } from "../../components/GithubSourceForm";
import {
  addWorkspaceDirs,
  defaultProject,
  draftFromRoom,
  memberChanges,
  nextRoomSettingsSection,
  removeWorkspaceDir,
  ROOM_SETTINGS_SECTIONS,
  roomUpdateInput,
  setDefaultProject,
  toggleMember,
  validateRoomSettingsDraft,
  type RoomSettingsDraft,
  type RoomSettingsSectionId,
} from "./roomSettings";
import {
  PERMISSION_MODE_OPTIONS,
  REPLY_MODE_OPTIONS,
} from "./roomSettingsOptions";

export interface RoomSettingsDrawerProps {
  open: boolean;
  room: Room;
  agents: Agent[];
  onClose: () => void;
  onSaved: (room: Room) => void;
  onDeleted: () => void;
  onOpenCleanup: () => void;
}

const IS_TAURI =
  typeof window !== "undefined" &&
  (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ !==
    undefined;

const FULL_ACCESS_WARNING =
  "完全访问会跳过审批与文件系统沙箱，智能体可以直接修改或删除工作区文件；仅在可信目录使用。";

/** 房间设置抽屉：概览、成员、编排、权限、目录与归档六个分区。 */
export function RoomSettingsDrawer({
  open,
  room,
  agents,
  onClose,
  onSaved,
  onDeleted,
  onOpenCleanup,
}: RoomSettingsDrawerProps) {
  const [section, setSection] = useState<RoomSettingsSectionId>("overview");
  const [draft, setDraft] = useState<RoomSettingsDraft>(() =>
    draftFromRoom(room),
  );
  const [workspaceInput, setWorkspaceInput] = useState("");
  const [saving, setSaving] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [sources, setSources] = useState<Source[]>([]);
  const [sourcesLoading, setSourcesLoading] = useState(false);
  const [sourcesError, setSourcesError] = useState<string | null>(null);
  const [sourcesNotice, setSourcesNotice] = useState<string | null>(null);
  const [sourceForm, setSourceForm] = useState<Source | "new" | null>(null);
  const [sourceBusyId, setSourceBusyId] = useState<number | null>(null);

  // 保存成功后父级会回写房间；草稿随服务端事实重置，避免继续提交旧值。
  useEffect(() => {
    setDraft(draftFromRoom(room));
  }, [room]);

  // 切到来源分区时按需拉取；离开分区后丢弃结果。
  useEffect(() => {
    if (!open || section !== "sources") {
      return;
    }
    let cancelled = false;
    setSourcesLoading(true);
    setSourcesError(null);
    api.rooms.sources
      .list(room.id)
      .then((items) => {
        if (!cancelled) {
          setSources(items);
        }
      })
      .catch((cause: unknown) => {
        if (!cancelled) {
          setSourcesError(errorMessage(cause));
        }
      })
      .finally(() => {
        if (!cancelled) {
          setSourcesLoading(false);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [open, room.id, section]);

  const refreshSources = async () => {
    const items = await api.rooms.sources.list(room.id);
    setSources(items);
  };

  const submitSource = async (input: SourceUpsertInput) => {
    if (sourceForm === "new") {
      await api.rooms.sources.create(room.id, input);
    } else if (sourceForm !== null) {
      await api.rooms.sources.update(sourceForm.id, input);
    }
    await refreshSources();
    setSourceForm(null);
    setSourcesNotice("来源已保存");
  };

  const pollSource = async (source: Source) => {
    setSourceBusyId(source.id);
    setSourcesError(null);
    setSourcesNotice(null);
    try {
      const result = await api.rooms.sources.poll(source.id);
      setSources((current) =>
        current.map((item) =>
          item.id === result.source.id ? result.source : item,
        ),
      );
      const report = result.report;
      setSourcesNotice(
        [
          `检查完成：新 issue ${report.issues}，评论 ${report.comments}，候选 ${report.candidates}，任务 ${report.tasks}`,
          report.error ?? null,
        ]
          .filter((part) => part !== null)
          .join("；"),
      );
    } catch (cause) {
      setSourcesError(errorMessage(cause));
    } finally {
      setSourceBusyId(null);
    }
  };

  const removeSource = async (source: Source) => {
    if (!window.confirm(`确认删除来源「${source.name}」？候选与触发记录会一并删除。`)) {
      return;
    }
    setSourceBusyId(source.id);
    setSourcesError(null);
    try {
      await api.rooms.sources.remove(source.id);
      setSources((current) => current.filter((item) => item.id !== source.id));
      if (sourceForm !== "new" && sourceForm?.id === source.id) {
        setSourceForm(null);
      }
    } catch (cause) {
      setSourcesError(errorMessage(cause));
    } finally {
      setSourceBusyId(null);
    }
  };

  const agentById = useMemo(() => {
    const map = new Map<number, Agent>();
    for (const agent of agents) {
      map.set(agent.id, agent);
    }
    return map;
  }, [agents]);
  const moderator =
    room.moderatorAgentId === null
      ? null
      : (agentById.get(room.moderatorAgentId) ?? null);
  const selectableAgents = agents.filter(
    (agent) => agent.builtinRole !== "moderator",
  );
  const activeSection =
    ROOM_SETTINGS_SECTIONS.find((item) => item.id === section) ??
    ROOM_SETTINGS_SECTIONS[0];

  const updateDraft = (patch: Partial<RoomSettingsDraft>) => {
    setDraft((current) => ({ ...current, ...patch }));
  };

  const moveSection = (
    event: KeyboardEvent<HTMLButtonElement>,
    current: RoomSettingsSectionId,
  ) => {
    const next = nextRoomSettingsSection(current, event.key);
    if (next === null) {
      return;
    }
    event.preventDefault();
    setSection(next);
    document.getElementById(`room-settings-tab-${next}`)?.focus();
  };

  const addDirectory = () => {
    if (workspaceInput.trim() === "") {
      return;
    }
    setDraft((current) =>
      addWorkspaceDirs(current, [workspaceInput]),
    );
    setWorkspaceInput("");
  };

  const pickDirectories = async () => {
    if (!IS_TAURI) {
      setError("浏览器预览不支持系统目录选择，请手动输入绝对路径。");
      return;
    }
    try {
      const { open: openDialog } = await import("@tauri-apps/plugin-dialog");
      const picked = await openDialog({
        directory: true,
        multiple: true,
        title: "选择房间工作空间目录",
      });
      const directories = Array.isArray(picked)
        ? picked
        : picked
          ? [picked]
          : [];
      if (directories.length > 0) {
        setDraft((current) => addWorkspaceDirs(current, directories));
      }
    } catch (cause) {
      setError(errorMessage(cause));
    }
  };

  const save = async () => {
    const validation = validateRoomSettingsDraft(draft);
    if (validation !== null) {
      setError(validation);
      return;
    }
    setSaving(true);
    setError(null);
    const changes = memberChanges(room, draft, room.moderatorAgentId);
    try {
      let updated = await api.rooms.update(room.id, roomUpdateInput(draft));
      for (const agentId of changes.removed) {
        updated = await api.rooms.removeMember(room.id, agentId);
      }
      for (const agentId of changes.added) {
        updated = await api.rooms.addMember(room.id, agentId);
      }
      onSaved(updated);
      setDraft(draftFromRoom(updated));
    } catch (cause) {
      const message = errorMessage(cause);
      // 成员增删可能已部分提交：回读服务端，避免抽屉继续显示旧成员。
      try {
        const rooms = await api.rooms.list();
        const fresh = rooms.find((item) => item.id === room.id);
        if (fresh !== undefined) {
          onSaved(fresh);
          setDraft(draftFromRoom(fresh));
        }
      } catch {
        // 回读失败时保留当前草稿与原始错误，用户可关闭后重开。
      }
      setError(message);
    } finally {
      setSaving(false);
    }
  };

  const removeRoom = async () => {
    if (deleting) {
      return;
    }
    if (
      !window.confirm(
        `确认删除房间「${room.name}」？房间内的消息、任务与讨论记录会一并删除。`,
      )
    ) {
      return;
    }
    setDeleting(true);
    setError(null);
    try {
      await api.rooms.remove(room.id);
      onDeleted();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setDeleting(false);
    }
  };

  const busy = saving || deleting;
  const close = () => {
    if (!busy) {
      onClose();
    }
  };

  return (
    <Dialog
      open={open}
      title="房间设置"
      onClose={close}
      panelClassName="room-settings-drawer"
      footer={
        <>
          <button
            type="button"
            className="btn btn-primary"
            onClick={() => void save()}
            disabled={busy}
          >
            {saving ? "保存中…" : "保存修改"}
          </button>
          <button
            type="button"
            className="btn btn-secondary"
            onClick={close}
            disabled={busy}
          >
            取消
          </button>
        </>
      }
    >
      <div className="room-settings-shell">
        <nav
          className="room-settings-nav"
          aria-label="房间设置分区"
          role="tablist"
          aria-orientation="vertical"
        >
          {ROOM_SETTINGS_SECTIONS.map((item) => (
            <button
              key={item.id}
              id={`room-settings-tab-${item.id}`}
              type="button"
              role="tab"
              aria-selected={section === item.id}
              aria-controls={
                section === item.id ? "room-settings-panel" : undefined
              }
              tabIndex={section === item.id ? 0 : -1}
              onClick={() => setSection(item.id)}
              onKeyDown={(event) => moveSection(event, item.id)}
            >
              {item.label}
            </button>
          ))}
        </nav>

        <section
          id="room-settings-panel"
          className="room-settings-body"
          role="tabpanel"
          aria-labelledby={`room-settings-tab-${activeSection.id}`}
        >
          {error !== null && (
            <p className="banner error" role="alert">
              {error}
            </p>
          )}

          {section === "overview" && (
            <div className="room-settings-section">
              <label className="field">
                <span className="field-label">名称</span>
                <input
                  value={draft.name}
                  onChange={(event) =>
                    updateDraft({ name: event.target.value })
                  }
                  placeholder="例如：设计讨论间"
                />
              </label>
              <dl className="room-settings-facts">
                <div>
                  <dt>创建时间</dt>
                  <dd>
                    {room.createdAt > 0
                      ? new Date(room.createdAt).toLocaleString("zh-CN")
                      : "—"}
                  </dd>
                </div>
                <div>
                  <dt>成员</dt>
                  <dd>{draft.memberIds.length} 名</dd>
                </div>
                <div>
                  <dt>主持人</dt>
                  <dd>{moderator?.name ?? "未配置"}</dd>
                </div>
              </dl>
            </div>
          )}

          {section === "members" && (
            <div className="room-settings-section">
              <p className="muted small">
                内置主持人「{moderator?.name ?? "Moon 主持人"}」会自动加入并担任主持人，不能在成员列表中移除或更换。
              </p>
              {selectableAgents.length === 0 ? (
                <p className="muted small">
                  还没有可选的智能体，请先到「智能体」页创建。
                </p>
              ) : (
                <fieldset className="member-picker-field">
                  <legend>普通成员</legend>
                  <div className="member-picker">
                    {selectableAgents.map((agent) => {
                      const checked = draft.memberIds.includes(agent.id);
                      return (
                        <label
                          key={agent.id}
                          className={
                            checked ? "chip-check checked" : "chip-check"
                          }
                        >
                          <input
                            type="checkbox"
                            checked={checked}
                            onChange={() =>
                              setDraft((current) =>
                                toggleMember(
                                  current,
                                  agent.id,
                                  room.moderatorAgentId,
                                ),
                              )
                            }
                          />
                          <span>{agent.name}</span>
                          {agent.status === "paused" && (
                            <span className="badge">已暂停</span>
                          )}
                        </label>
                      );
                    })}
                  </div>
                </fieldset>
              )}
            </div>
          )}

          {section === "orchestration" && (
            <div className="room-settings-section">
              <label className="field">
                <span className="field-label">默认项目</span>
                <select
                  aria-label="默认项目"
                  value={defaultProject(draft) ?? ""}
                  onChange={(event) =>
                    setDraft((current) =>
                      setDefaultProject(current, event.target.value),
                    )
                  }
                  disabled={draft.workspaceDirs.length === 0}
                >
                  {draft.workspaceDirs.length === 0 ? (
                    <option value="">请选择默认项目</option>
                  ) : (
                    draft.workspaceDirs.map((directory) => (
                      <option key={directory} value={directory}>
                        {directory}
                      </option>
                    ))
                  )}
                </select>
                <span className="field-hint">
                  默认项目会移到目录首位，并作为智能体运行目录。
                </span>
              </label>

              <fieldset className="reply-mode-field">
                <legend>无 @ 行为</legend>
                {REPLY_MODE_OPTIONS.map((option) => (
                  <label key={option.value} className="reply-mode-option">
                    <input
                      type="radio"
                      name="noMentionMode"
                      value={option.value}
                      checked={draft.noMentionMode === option.value}
                      onChange={() =>
                        updateDraft({ noMentionMode: option.value })
                      }
                    />
                    <span>
                      <span className="reply-mode-label">{option.label}</span>
                      <span className="field-hint">{option.hint}</span>
                    </span>
                  </label>
                ))}
              </fieldset>

              <label className="field">
                <span className="field-label">讨论轮数上限</span>
                <input
                  type="number"
                  min={1}
                  max={50}
                  step={1}
                  value={draft.discussionMaxRounds}
                  onChange={(event) =>
                    updateDraft({
                      discussionMaxRounds: event.target.value,
                    })
                  }
                />
                <span className="field-hint">
                  主持人发起讨论时可在此范围内选择轮数；修改只影响之后新发起的讨论。
                </span>
              </label>
            </div>
          )}

          {section === "permissions" && (
            <div className="room-settings-section">
              <fieldset className="reply-mode-field">
                <legend>权限模式</legend>
                {PERMISSION_MODE_OPTIONS.map((option) => (
                  <label key={option.value} className="reply-mode-option">
                    <input
                      type="radio"
                      name="permissionMode"
                      value={option.value}
                      checked={draft.permissionMode === option.value}
                      onChange={() =>
                        updateDraft({ permissionMode: option.value })
                      }
                    />
                    <span>
                      <span className="reply-mode-label">{option.label}</span>
                      <span className="field-hint">{option.hint}</span>
                    </span>
                  </label>
                ))}
              </fieldset>
              {draft.permissionMode === "full" && (
                <p className="field-hint permission-warning" role="alert">
                  {FULL_ACCESS_WARNING}
                </p>
              )}
            </div>
          )}

          {section === "directories" && (
            <div className="room-settings-section">
              {draft.workspaceDirs.length === 0 ? (
                <p className="muted small">尚未选择目录，至少需要一个。</p>
              ) : (
                <ul className="workspace-list">
                  {draft.workspaceDirs.map((directory, index) => (
                    <li key={directory} className="workspace-item">
                      <span className="workspace-role">
                        {index === 0 ? "默认项目" : "附加"}
                      </span>
                      <span className="workspace-path" title={directory}>
                        {directory}
                      </span>
                      <button
                        type="button"
                        className="btn btn-ghost btn-sm"
                        onClick={() =>
                          setDraft((current) =>
                            removeWorkspaceDir(current, directory),
                          )
                        }
                        disabled={busy || draft.workspaceDirs.length <= 1}
                      >
                        移除
                      </button>
                    </li>
                  ))}
                </ul>
              )}
              <div className="workspace-actions">
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={() => void pickDirectories()}
                  disabled={busy}
                >
                  选择目录…
                </button>
                <input
                  className="input"
                  aria-label="目录路径"
                  value={workspaceInput}
                  onChange={(event) => setWorkspaceInput(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") {
                      event.preventDefault();
                      addDirectory();
                    }
                  }}
                  placeholder="输入本机绝对路径，例如 E:\workspace\demo"
                />
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={addDirectory}
                  disabled={busy || workspaceInput.trim() === ""}
                >
                  添加
                </button>
              </div>
              <p className="field-hint">
                第一个目录作为智能体运行目录，其余目录作为附加目录传给 harness；至少一个，最多 32 个。
              </p>
            </div>
          )}

          {section === "sources" && (
            <div className="room-settings-section">
              <p className="field-hint">
                GitHub 轮询来源：按仓库与白名单/关键词规则研判 issue 与评论；观察模式生成候选，自动模式直接建任务。令牌只保存在本机，响应与列表始终掩码。
              </p>
              {sourcesNotice !== null && (
                <p className="banner success" role="status">
                  {sourcesNotice}
                </p>
              )}
              {sourcesError !== null && (
                <p className="banner error" role="alert">
                  {sourcesError}
                </p>
              )}
              {sourceForm !== null ? (
                <GithubSourceForm
                  initial={sourceForm === "new" ? null : sourceForm}
                  onSubmit={submitSource}
                  onCancel={() => setSourceForm(null)}
                />
              ) : sourcesLoading ? (
                <p className="muted small">来源加载中…</p>
              ) : (
                <>
                  {sources.length === 0 ? (
                    <p className="muted small">还没有来源。</p>
                  ) : (
                    <ul className="source-list">
                      {sources.map((source) => {
                        const busy = sourceBusyId === source.id;
                        return (
                          <li key={source.id} className="source-item">
                            <div className="source-main">
                              <span className="source-name">{source.name}</span>
                              <span className="source-repo">
                                {source.config.repo}
                              </span>
                            </div>
                            <div className="source-meta">
                              <span
                                className={`badge source-mode source-mode--${source.mode}`}
                              >
                                {source.mode === "off"
                                  ? "关闭"
                                  : source.mode === "observe"
                                    ? "观察"
                                    : "自动"}
                              </span>
                              <span className="muted small">
                                最近检查：
                                {source.state.lastPolledAt !== undefined
                                  ? new Date(
                                      source.state.lastPolledAt,
                                    ).toLocaleString("zh-CN")
                                  : "尚未检查"}
                              </span>
                              {source.state.lastError !== undefined && (
                                <span className="danger-text small">
                                  {source.state.lastError}
                                </span>
                              )}
                            </div>
                            <div className="source-actions">
                              <button
                                type="button"
                                className="btn btn-secondary btn-sm"
                                onClick={() => void pollSource(source)}
                                disabled={busy}
                              >
                                {busy ? "检查中…" : "立即检查"}
                              </button>
                              <button
                                type="button"
                                className="btn btn-ghost btn-sm"
                                onClick={() => setSourceForm(source)}
                                disabled={busy}
                              >
                                编辑
                              </button>
                              <button
                                type="button"
                                className="btn btn-ghost btn-sm danger-text"
                                onClick={() => void removeSource(source)}
                                disabled={busy}
                              >
                                删除
                              </button>
                            </div>
                          </li>
                        );
                      })}
                    </ul>
                  )}
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    onClick={() => {
                      setSourcesNotice(null);
                      setSourceForm("new");
                    }}
                  >
                    新建来源
                  </button>
                </>
              )}
            </div>
          )}

          {section === "archive" && (
            <div className="room-settings-section">
              <section className="room-settings-danger">
                <h3>清理历史</h3>
                <p className="field-hint">
                  删除或隐藏旧聊天记录，保留任务、讨论与委派记录；运行中无法清理。
                </p>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={onOpenCleanup}
                  disabled={busy}
                >
                  清理历史…
                </button>
              </section>
              <section className="room-settings-danger">
                <h3>删除房间</h3>
                <p className="field-hint">
                  删除后无法恢复；房间内的消息、任务与讨论记录会一并删除。
                </p>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm danger-text"
                  onClick={() => void removeRoom()}
                  disabled={busy}
                >
                  {deleting ? "删除中…" : "删除房间"}
                </button>
              </section>
            </div>
          )}
        </section>
      </div>
    </Dialog>
  );
}
