import { useCallback, useEffect, useRef, useState, type ChangeEvent, type ReactNode } from "react";
import { useParams } from "react-router-dom";
import type { Agent, Room } from "@moon/shared";
import { api, errorMessage, type RoomSkills } from "../api/client";
import { PageHeader } from "../components/layout/PageHeader";

type SkillMode = "all" | "selected" | "none";

/** 绑定语义：null 全部、[] 不注入、数组为白名单。 */
function modeFor(binding: string[] | null): SkillMode {
  if (binding === null) return "all";
  return binding.length === 0 ? "none" : "selected";
}

function isSkillMode(value: string): value is SkillMode {
  return value === "all" || value === "selected" || value === "none";
}

function emptySkillsText(skills: RoomSkills): string {
  if (!skills.available) return "房间主工作区不可用。";
  if (!skills.exists) return "主工作区没有 .agents/skills 目录。";
  return "房间主工作区没有技能。";
}

interface SkillRowProps {
  name: string;
  description?: string;
  path?: string;
  checked: boolean;
  disabled: boolean;
  onToggle?: () => void;
  /** 管理动作：仅真实技能行提供。 */
  busy?: boolean;
  previewOpen?: boolean;
  onPreview?: () => void;
  onRemove?: () => void;
  children?: ReactNode;
}

function SkillRow({
  name,
  description,
  path,
  checked,
  disabled,
  onToggle,
  busy = false,
  previewOpen = false,
  onPreview,
  onRemove,
  children,
}: SkillRowProps) {
  return (
    <li className="agent-skills-item">
      {onToggle !== undefined ? (
        <label className="agent-skills-item-head">
          <input
            type="checkbox"
            checked={checked}
            onChange={onToggle}
            disabled={disabled}
          />
          <span className="agent-skills-item-name">{name}</span>
        </label>
      ) : (
        <span className="agent-skills-item-name">{name}</span>
      )}
      {description !== undefined && (
        <p className="agent-skills-desc">
          {description === "" ? "（无描述）" : description}
        </p>
      )}
      {path !== undefined && <p className="agent-skills-path">{path}</p>}
      {(onPreview !== undefined || onRemove !== undefined) && (
        <div className="agent-skills-row-actions">
          {onPreview !== undefined && (
            <button
              className="btn btn-secondary btn-sm"
              type="button"
              onClick={onPreview}
              disabled={busy}
              aria-expanded={previewOpen}
            >
              {previewOpen ? "收起预览" : "预览"}
            </button>
          )}
          {onRemove !== undefined && (
            <button
              className="btn btn-ghost btn-sm"
              type="button"
              onClick={onRemove}
              disabled={busy}
            >
              删除
            </button>
          )}
        </div>
      )}
      {children}
    </li>
  );
}

/** 技能绑定页：按来源房间浏览技能目录，保存智能体级的三态绑定。 */
export default function AgentSkillsPage() {
  const { id } = useParams<{ id: string }>();
  const agentId = Number(id);

  const [agent, setAgent] = useState<Agent | null>(null);
  const [rooms, setRooms] = useState<Room[]>([]);
  const [roomId, setRoomId] = useState<number | null>(null);
  const [roomSkills, setRoomSkills] = useState<RoomSkills | null>(null);
  const [binding, setBinding] = useState<string[] | null>(null);
  const [mode, setMode] = useState<SkillMode>("all");
  const [selected, setSelected] = useState<Set<string>>(new Set());

  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [skillsLoading, setSkillsLoading] = useState(false);
  const [skillsError, setSkillsError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [previewName, setPreviewName] = useState<string | null>(null);
  const [previewContent, setPreviewContent] = useState<string | null>(null);
  const [previewPath, setPreviewPath] = useState<string | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [removingName, setRemovingName] = useState<string | null>(null);
  const previewRequestRef = useRef(0);

  const load = useCallback(async () => {
    if (!Number.isSafeInteger(agentId) || agentId <= 0) {
      setLoading(false);
      setLoadError("智能体 id 不合法");
      return;
    }
    setLoading(true);
    setLoadError(null);
    try {
      const [agents, allRooms] = await Promise.all([
        api.agents.list(),
        api.rooms.list(),
      ]);
      const found = agents.find((item) => item.id === agentId) ?? null;
      if (found === null) {
        setAgent(null);
        setRooms([]);
        setRoomId(null);
        setLoadError("智能体不存在");
        return;
      }
      const memberRooms = allRooms.filter((room) =>
        room.memberIds.includes(agentId),
      );
      setAgent(found);
      setRooms(memberRooms);
      setRoomId(memberRooms[0]?.id ?? null);
    } catch (cause) {
      setLoadError(errorMessage(cause));
    } finally {
      setLoading(false);
    }
  }, [agentId]);

  useEffect(() => {
    void load();
  }, [load]);

  const loadRoom = useCallback(
    async (targetRoomId: number) => {
      // 使在途预览请求失效，避免旧房间响应落到新房间。
      previewRequestRef.current += 1;
      setSkillsLoading(true);
      setSkillsError(null);
      setSaveError(null);
      setSaved(false);
      setPreviewName(null);
      setPreviewContent(null);
      setPreviewPath(null);
      setPreviewError(null);
      setPreviewLoading(false);
      try {
        const [agentSkills, roomCatalog] = await Promise.all([
          api.agents.skills.get(agentId, targetRoomId),
          api.rooms.skills.list(targetRoomId),
        ]);
        const nextBinding = agentSkills.binding ?? null;
        setRoomSkills(roomCatalog);
        setBinding(nextBinding);
        setMode(modeFor(nextBinding));
        setSelected(
          new Set(
            nextBinding === null
              ? roomCatalog.skills.map((skill) => skill.name)
              : nextBinding,
          ),
        );
      } catch (cause) {
        setRoomSkills(null);
        setSkillsError(errorMessage(cause));
      } finally {
        setSkillsLoading(false);
      }
    },
    [agentId],
  );

  useEffect(() => {
    if (roomId === null) {
      setRoomSkills(null);
      return;
    }
    void loadRoom(roomId);
  }, [roomId, loadRoom]);

  const knownNames = roomSkills?.skills.map((skill) => skill.name) ?? [];
  const knownSet = new Set(knownNames);
  const unknownBindings = (binding ?? []).filter((name) => !knownSet.has(name));
  const savedSelection = new Set(binding ?? []);
  const dirty =
    mode !== modeFor(binding) ||
    (mode === "selected" &&
      (selected.size !== savedSelection.size ||
        [...selected].some((name) => !savedSelection.has(name))));

  const resetSaved = () => {
    setSaved(false);
    setSaveError(null);
  };

  const changeMode = (next: SkillMode) => {
    setMode(next);
    resetSaved();
  };

  const toggleSkill = (name: string) => {
    setSelected((current) => {
      const next = new Set(current);
      if (next.has(name)) {
        next.delete(name);
      } else {
        next.add(name);
      }
      return next;
    });
    resetSaved();
  };

  const changeRoom = (event: ChangeEvent<HTMLSelectElement>) => {
    const next = Number(event.target.value);
    if (next === roomId) return;
    if (dirty && !window.confirm("切换来源房间会放弃未保存的修改，继续？")) {
      event.target.value = roomId === null ? "" : String(roomId);
      return;
    }
    setRoomId(next);
  };

  const buildPayload = (): string[] | null => {
    if (mode === "all") return null;
    if (mode === "none") return [];
    const ordered = [...knownNames, ...unknownBindings].filter((name) =>
      selected.has(name),
    );
    for (const name of selected) {
      if (!ordered.includes(name)) ordered.push(name);
    }
    return ordered;
  };

  const save = async () => {
    if (saving || !dirty) return;
    setSaving(true);
    resetSaved();
    try {
      const updated = await api.agents.skills.update(agentId, buildPayload());
      const nextBinding = updated.skills ?? null;
      setBinding(nextBinding);
      setMode(modeFor(nextBinding));
      setSelected(new Set(nextBinding ?? knownNames));
      setSaved(true);
    } catch (cause) {
      setSaveError(errorMessage(cause));
    } finally {
      setSaving(false);
    }
  };

  const togglePreview = async (name: string) => {
    if (previewName === name) {
      previewRequestRef.current += 1;
      setPreviewName(null);
      setPreviewContent(null);
      setPreviewPath(null);
      setPreviewError(null);
      setPreviewLoading(false);
      return;
    }
    if (roomId === null) return;
    const requestId = (previewRequestRef.current += 1);
    setPreviewName(name);
    setPreviewContent(null);
    setPreviewPath(null);
    setPreviewError(null);
    setPreviewLoading(true);
    try {
      const content = await api.rooms.skills.read(roomId, name);
      if (previewRequestRef.current !== requestId) return;
      setPreviewContent(content.content);
      setPreviewPath(content.path);
    } catch (cause) {
      if (previewRequestRef.current !== requestId) return;
      setPreviewError(errorMessage(cause));
    } finally {
      if (previewRequestRef.current === requestId) {
        setPreviewLoading(false);
      }
    }
  };

  const removeSkill = async (name: string) => {
    if (removingName !== null || roomId === null) return;
    const message = dirty
      ? `删除技能「${name}」？将删除工作区 .agents/skills/${name} 目录，未保存的绑定修改也会放弃。`
      : `删除技能「${name}」？将删除工作区 .agents/skills/${name} 目录。`;
    if (!window.confirm(message)) {
      return;
    }
    setRemovingName(name);
    resetSaved();
    try {
      await api.rooms.skills.remove(roomId, name);
      await loadRoom(roomId);
    } catch (cause) {
      setSaveError(errorMessage(cause));
    } finally {
      setRemovingName(null);
    }
  };

  const builtin = agent !== null && agent.builtinRole !== null;
  const disabled = saving || builtin;

  return (
    <section className="page">
      <PageHeader
        title="技能绑定"
        subtitle={
          agent !== null ? `${agent.name} 的技能绑定；绑定保存在智能体上，对所有房间生效。` : "查看并编辑智能体使用的技能绑定。"
        }
        backTo="/agents"
        backLabel="返回智能体"
      />

      {loading ? (
        <div className="card" role="status"><span className="muted">正在加载技能绑定…</span></div>
      ) : loadError !== null ? (
        <div className="banner error" role="alert">
          <span>{loadError}</span>
          <button className="btn btn-secondary btn-sm" type="button" onClick={() => void load()}>重试</button>
        </div>
      ) : agent !== null ? (
        <div className="card agent-skills-panel">
          {builtin && <p className="banner" role="status">内置主持人的技能绑定由系统管理，这里只能查看。</p>}

          {rooms.length === 0 ? (
            <p className="muted">该智能体还没有加入任何普通房间。</p>
          ) : (
            <>
              {saved && <div className="banner success" role="status">已保存；下一次运行生效。</div>}
              {saveError !== null && <div className="banner error" role="alert">{saveError}</div>}

              <div className="field">
                <label className="field-label" htmlFor="agent-skills-room">来源房间</label>
                <select id="agent-skills-room" className="input" value={roomId ?? ""} onChange={changeRoom} disabled={saving || skillsLoading}>
                  {rooms.map((room) => <option key={room.id} value={room.id}>{room.name}</option>)}
                </select>
                <span className="field-hint">来源房间只用于浏览技能目录；绑定对智能体的所有房间生效。</span>
              </div>

              {skillsLoading ? (
                <div role="status"><span className="muted">正在加载技能目录…</span></div>
              ) : skillsError !== null ? (
                <div className="banner error" role="alert">
                  <span>{skillsError}</span>
                  <button className="btn btn-secondary btn-sm" type="button" onClick={() => { if (roomId !== null) void loadRoom(roomId); }}>重试</button>
                </div>
              ) : roomSkills !== null ? (
                <>
                  <p className="agent-skills-workspace">
                    主工作区：{roomSkills.workspaceDir}
                  </p>
                  <div className="agent-skills-summary">
                    <span>
                      共 {roomSkills.total} / {roomSkills.limit} 个技能
                    </span>
                    <span>
                      单文件上限 {Math.round(roomSkills.maxSkillBytes / 1024)} KiB
                    </span>
                    {roomSkills.truncated && (
                      <span>（仅展示前 {roomSkills.skills.length} 个）</span>
                    )}
                  </div>

                  <div className="field">
                    <label className="field-label" htmlFor="agent-skills-mode">技能注入方式</label>
                    <select id="agent-skills-mode" className="input" value={mode} onChange={(event) => { if (isSkillMode(event.target.value)) changeMode(event.target.value); }} disabled={disabled}>
                      <option value="all">使用房间全部技能</option>
                      <option value="selected">仅使用选中的技能</option>
                      <option value="none">不注入任何技能</option>
                    </select>
                  </div>

                  {roomSkills.skills.length === 0 ? (
                    <p className="banner">{emptySkillsText(roomSkills)}</p>
                  ) : (
                    <ul className="agent-skills-list" aria-label="房间技能">
                      {roomSkills.skills.map((skill) => (
                        <SkillRow
                          key={skill.name}
                          name={skill.name}
                          description={skill.description}
                          path={skill.path}
                          checked={selected.has(skill.name)}
                          disabled={disabled}
                          onToggle={
                            mode === "selected"
                              ? () => toggleSkill(skill.name)
                              : undefined
                          }
                          busy={removingName !== null}
                          previewOpen={previewName === skill.name}
                          onPreview={() => void togglePreview(skill.name)}
                          onRemove={() => void removeSkill(skill.name)}
                        >
                          {previewName === skill.name && (
                            <div className="agent-skills-preview">
                              {previewLoading ? (
                                <span className="muted">正在读取…</span>
                              ) : previewError !== null ? (
                                <div className="banner error" role="alert">
                                  {previewError}
                                </div>
                              ) : previewContent !== null ? (
                                <>
                                  {previewPath !== null && (
                                    <p className="agent-skills-preview-path">
                                      {previewPath}
                                    </p>
                                  )}
                                  <pre className="agent-skills-preview-content">
                                    {previewContent}
                                  </pre>
                                </>
                              ) : null}
                            </div>
                          )}
                        </SkillRow>
                      ))}
                    </ul>
                  )}

                  {mode === "selected" && unknownBindings.length > 0 && (
                    <div className="agent-skills-unknown">
                      <h2>其他绑定</h2>
                      <p className="agent-skills-note">这些技能未出现在当前房间展示的技能中（目录可能被截断，或属于其他房间）；默认保留，取消勾选后保存才会移除。</p>
                      <ul className="agent-skills-list">
                        {unknownBindings.map((name) => (
                          <SkillRow
                            key={name}
                            name={name}
                            checked={selected.has(name)}
                            disabled={disabled}
                            onToggle={() => toggleSkill(name)}
                          />
                        ))}
                      </ul>
                    </div>
                  )}

                  {!builtin && (
                    <div className="agent-skills-actions">
                      <button type="button" className="btn btn-primary" onClick={() => void save()} disabled={!dirty || saving}>
                        {saving ? "保存中…" : "保存绑定"}
                      </button>
                      {!dirty && !saving && <span className="muted small">没有未保存的修改。</span>}
                    </div>
                  )}
                </>
              ) : null}
            </>
          )}
        </div>
      ) : null}
    </section>
  );
}
