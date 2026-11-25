import { useCallback, useEffect, useMemo, useState } from "react";
import type { Room } from "@moon/shared";
import {
  api,
  errorMessage,
  type WorkflowDefinition,
  type WorkflowRun,
  type WorkflowRunDetail,
  type WorkflowStep,
  type WorkflowTrigger,
} from "../api/client";
import { EmptyState } from "../components/layout/EmptyState";
import { PageHeader } from "../components/layout/PageHeader";

const RUN_STATUS_LABELS: Record<WorkflowRun["status"], string> = {
  running: "运行中",
  paused: "已暂停",
  completed: "已完成",
  stopped: "已停止",
  failed: "失败",
  cancelled: "已取消",
};

const STEP_STATUS_LABELS: Record<WorkflowStep["status"], string> = {
  running: "运行中",
  waiting: "等待输入",
  done: "完成",
  failed: "失败",
};

function formatTime(ms: number | null): string {
  return ms === null ? "—" : new Date(ms).toLocaleString("zh-CN");
}

function parseJson(text: string, label: string): unknown {
  const trimmed = text.trim();
  if (trimmed === "") {
    return null;
  }
  try {
    return JSON.parse(trimmed);
  } catch {
    throw new Error(`${label} 不是合法 JSON`);
  }
}

function askOptions(step: WorkflowStep): string[] {
  const input = (step.input ?? {}) as { options?: unknown };
  return Array.isArray(input.options)
    ? input.options.filter((item): item is string => typeof item === "string")
    : [];
}

/** 工作流定义、运行与触发器管理页。 */
export default function WorkflowsPage() {
  const [definitions, setDefinitions] = useState<WorkflowDefinition[]>([]);
  const [runs, setRuns] = useState<WorkflowRun[]>([]);
  const [rooms, setRooms] = useState<Room[]>([]);
  const [detail, setDetail] = useState<WorkflowRunDetail | null>(null);
  const [triggers, setTriggers] = useState<WorkflowTrigger[]>([]);
  const [loading, setLoading] = useState(true);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  const [startName, setStartName] = useState("");
  const [startRoomId, setStartRoomId] = useState<number | null>(null);
  const [payloadText, setPayloadText] = useState("{}");
  const [answerText, setAnswerText] = useState("");
  const [signalText, setSignalText] = useState("{}");

  const [triggerRoomId, setTriggerRoomId] = useState<number | null>(null);
  const [triggerName, setTriggerName] = useState("");
  const [triggerWorkflow, setTriggerWorkflow] = useState("");
  const [issuedToken, setIssuedToken] = useState<string | null>(null);

  const validDefinitions = useMemo(
    () => definitions.filter((definition) => definition.valid),
    [definitions],
  );

  const load = useCallback(async (): Promise<void> => {
    try {
      const [nextDefinitions, nextRuns, nextRooms] = await Promise.all([
        api.workflows.definitions(),
        api.workflows.listRuns(),
        api.rooms.list(),
      ]);
      setDefinitions(nextDefinitions);
      setRuns(nextRuns);
      setRooms(nextRooms);
      setStartName(
        (current) =>
          current || nextDefinitions.find((item) => item.valid)?.name || "",
      );
      setTriggerWorkflow(
        (current) =>
          current || nextDefinitions.find((item) => item.valid)?.name || "",
      );
      setStartRoomId((current) => current ?? nextRooms[0]?.id ?? null);
      setTriggerRoomId((current) => current ?? nextRooms[0]?.id ?? null);
      setError(null);
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const loadTriggers = useCallback(async (roomId: number): Promise<void> => {
    try {
      setTriggers(await api.workflowTriggers.list(roomId));
    } catch (cause) {
      setActionError(errorMessage(cause));
    }
  }, []);

  useEffect(() => {
    if (triggerRoomId !== null) {
      void loadTriggers(triggerRoomId);
    }
  }, [triggerRoomId, loadTriggers]);

  async function perform(action: () => Promise<void>): Promise<void> {
    setPending(true);
    setActionError(null);
    try {
      await action();
    } catch (cause) {
      setActionError(errorMessage(cause));
    } finally {
      setPending(false);
    }
  }

  async function refreshRuns(): Promise<void> {
    setRuns(await api.workflows.listRuns());
  }

  async function selectRun(id: number): Promise<void> {
    setDetail(await api.workflows.getRun(id));
    setAnswerText("");
    setSignalText("{}");
  }

  function startRun(): void {
    void perform(async () => {
      if (startName === "" || startRoomId === null) {
        throw new Error("请选择工作流与房间");
      }
      const payload = parseJson(payloadText, "payload");
      const run = await api.workflows.start(startName, startRoomId, payload);
      await refreshRuns();
      await selectRun(run.id);
    });
  }

  function resumeRun(): void {
    void perform(async () => {
      if (detail === null) {
        return;
      }
      await api.workflows.resume(detail.run.id);
      await refreshRuns();
      await selectRun(detail.run.id);
    });
  }

  function cancelRun(): void {
    void perform(async () => {
      if (detail === null) {
        return;
      }
      await api.workflows.cancel(detail.run.id);
      await refreshRuns();
      await selectRun(detail.run.id);
    });
  }

  function answer(step: WorkflowStep, value: unknown): void {
    void perform(async () => {
      if (detail === null) {
        return;
      }
      await api.workflows.answer(detail.run.id, step.name, value);
      await refreshRuns();
      await selectRun(detail.run.id);
    });
  }

  function sendSignal(step: WorkflowStep): void {
    void perform(async () => {
      if (detail === null) {
        return;
      }
      const payload = parseJson(signalText, "signal payload");
      await api.workflows.signal(detail.run.id, step.name, payload);
      await refreshRuns();
      await selectRun(detail.run.id);
    });
  }

  function createTrigger(): void {
    void perform(async () => {
      if (triggerRoomId === null) {
        throw new Error("请选择房间");
      }
      const created = await api.workflowTriggers.create(triggerRoomId, {
        name: triggerName.trim(),
        workflowName: triggerWorkflow,
      });
      setIssuedToken(created.token);
      setTriggerName("");
      await loadTriggers(triggerRoomId);
    });
  }

  function removeTrigger(trigger: WorkflowTrigger): void {
    void perform(async () => {
      await api.workflowTriggers.remove(trigger.id);
      if (triggerRoomId !== null) {
        await loadTriggers(triggerRoomId);
      }
    });
  }

  const waitingStep =
    detail?.steps.find((step) => step.status === "waiting") ?? null;

  return (
    <div className="page">
      <PageHeader
        title="工作流"
        subtitle="脚本化工作流的定义、运行与房间触发器；等待中的运行需要回答或信号才能继续。"
      />

      {error !== null && (
        <p className="banner error" role="alert">
          {error}
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={() => void load()}
          >
            重试
          </button>
        </p>
      )}
      {actionError !== null && (
        <p className="banner error" role="alert">
          {actionError}
        </p>
      )}
      {issuedToken !== null && (
        <p className="banner" role="status">
          触发器已创建，令牌只显示一次：<code className="workflows-token">{issuedToken}</code>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={() => setIssuedToken(null)}
          >
            我已保存
          </button>
        </p>
      )}

      <div className="workflows-grid">
        <section className="card form-stack" aria-label="工作流定义">
          <h2 className="card-title">定义</h2>
          {loading ? (
            <p>加载中…</p>
          ) : definitions.length === 0 ? (
            <EmptyState
              title="还没有工作流"
              description="在数据目录的 workflows/ 下放置 .js 脚本后刷新。"
            />
          ) : (
            <ul className="workflows-list">
              {definitions.map((definition) => (
                <li
                  className="workflows-row"
                  key={`${definition.file}:${definition.name}:${definition.version}`}
                >
                  <div className="workflows-row-main">
                    <strong>{definition.name}</strong>
                    <small>
                      v{definition.version} · {definition.file}
                    </small>
                    {!definition.valid && (
                      <small className="danger-text">
                        {definition.error ?? "脚本无效"}
                      </small>
                    )}
                  </div>
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    disabled={!definition.valid || pending}
                    onClick={() => {
                      setStartName(definition.name);
                      setPayloadText("{}");
                    }}
                  >
                    选择
                  </button>
                </li>
              ))}
            </ul>
          )}

          <h2 className="card-title">启动运行</h2>
          <label className="field">
            <span>工作流</span>
            <select
              value={startName}
              onChange={(event) => setStartName(event.target.value)}
            >
              {validDefinitions.length === 0 && <option value="">无可用工作流</option>}
              {validDefinitions.map((definition) => (
                <option
                  key={`${definition.name}:${definition.version}`}
                  value={definition.name}
                >
                  {definition.name} v{definition.version}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            <span>房间</span>
            <select
              value={startRoomId ?? ""}
              onChange={(event) =>
                setStartRoomId(
                  event.target.value === "" ? null : Number(event.target.value),
                )
              }
            >
              {rooms.length === 0 && <option value="">无可用房间</option>}
              {rooms.map((room) => (
                <option key={room.id} value={room.id}>
                  {room.name}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            <span>payload（JSON）</span>
            <textarea
              rows={3}
              value={payloadText}
              onChange={(event) => setPayloadText(event.target.value)}
            />
          </label>
          <button
            type="button"
            className="btn btn-primary"
            disabled={pending || startName === "" || startRoomId === null}
            onClick={startRun}
          >
            启动
          </button>
        </section>

        <section className="card form-stack" aria-label="工作流运行">
          <h2 className="card-title">运行</h2>
          <div>
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={() => void perform(refreshRuns)}
            >
              刷新
            </button>
          </div>
          {runs.length === 0 ? (
            <EmptyState title="还没有运行" description="启动一个工作流后会在这里出现。" />
          ) : (
            <ul className="workflows-list">
              {runs.map((run) => (
                <li key={run.id}>
                  <button
                    type="button"
                    className={`workflows-row workflows-row-button${
                      detail?.run.id === run.id ? " selected" : ""
                    }`}
                    onClick={() => void perform(() => selectRun(run.id))}
                  >
                    <span className="workflows-row-main">
                      <strong>
                        #{run.id} {run.title ?? run.name}
                      </strong>
                      <small>
                        {RUN_STATUS_LABELS[run.status]} · 房间 {run.roomId} ·{" "}
                        {formatTime(run.createdAt)}
                      </small>
                      {run.error !== null && (
                        <small className="danger-text">{run.error}</small>
                      )}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>

      {detail !== null && (
        <section className="card form-stack" aria-label="运行详情">
          <h2 className="card-title">
            #{detail.run.id} {detail.run.title ?? detail.run.name}
          </h2>
          <p>
            状态：{RUN_STATUS_LABELS[detail.run.status]} · 版本 v
            {detail.run.version} · 房间 {detail.run.roomId}
          </p>
          {detail.run.error !== null && <p className="danger-text">{detail.run.error}</p>}
          <div className="workflows-actions">
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              disabled={pending || detail.run.status !== "paused" || waitingStep !== null}
              onClick={resumeRun}
            >
              恢复
            </button>
            <button
              type="button"
              className="btn btn-danger btn-sm"
              disabled={
                pending ||
                (detail.run.status !== "running" && detail.run.status !== "paused")
              }
              onClick={cancelRun}
            >
              取消
            </button>
          </div>

          <h3 className="card-title">步骤</h3>
          {detail.steps.length === 0 ? (
            <p>还没有步骤。</p>
          ) : (
            <ul className="workflows-list">
              {detail.steps.map((step) => (
                <li className="workflows-row" key={step.id}>
                  <div className="workflows-row-main">
                    <strong>
                      {step.name} <small>{step.kind}</small>
                    </strong>
                    <small>
                      {STEP_STATUS_LABELS[step.status]} · {formatTime(step.startedAt)}
                    </small>
                    {step.error !== null && (
                      <small className="danger-text">{step.error}</small>
                    )}
                  </div>
                  <code className="workflows-result">
                    {step.result === undefined || step.result === null
                      ? ""
                      : JSON.stringify(step.result)}
                  </code>
                </li>
              ))}
            </ul>
          )}

          {waitingStep !== null && waitingStep.kind === "ask" && (
            <div className="form-stack" aria-label="回答问题">
              <h3 className="card-title">
                {String(
                  (waitingStep.input as { question?: string } | null)?.question ??
                    waitingStep.name,
                )}
              </h3>
              {askOptions(waitingStep).length > 0 && (
                <div className="workflows-actions">
                  {askOptions(waitingStep).map((option) => (
                    <button
                      type="button"
                      key={option}
                      className="btn btn-secondary btn-sm"
                      disabled={pending}
                      onClick={() => answer(waitingStep, option)}
                    >
                      {option}
                    </button>
                  ))}
                </div>
              )}
              <label className="field">
                <span>回答</span>
                <textarea
                  rows={2}
                  value={answerText}
                  onChange={(event) => setAnswerText(event.target.value)}
                />
              </label>
              <button
                type="button"
                className="btn btn-primary btn-sm"
                disabled={pending || answerText.trim() === ""}
                onClick={() => answer(waitingStep, answerText)}
              >
                提交回答
              </button>
            </div>
          )}

          {waitingStep !== null && waitingStep.kind === "wait" && (
            <div className="form-stack" aria-label="发送信号">
              <h3 className="card-title">等待信号：{waitingStep.name}</h3>
              <label className="field">
                <span>signal payload（JSON）</span>
                <textarea
                  rows={2}
                  value={signalText}
                  onChange={(event) => setSignalText(event.target.value)}
                />
              </label>
              <button
                type="button"
                className="btn btn-primary btn-sm"
                disabled={pending}
                onClick={() => sendSignal(waitingStep)}
              >
                发送信号
              </button>
            </div>
          )}
        </section>
      )}

      <section className="card form-stack" aria-label="工作流触发器">
        <h2 className="card-title">触发器</h2>
        <label className="field">
          <span>房间</span>
          <select
            value={triggerRoomId ?? ""}
            onChange={(event) =>
              setTriggerRoomId(
                event.target.value === "" ? null : Number(event.target.value),
              )
            }
          >
            {rooms.length === 0 && <option value="">无可用房间</option>}
            {rooms.map((room) => (
              <option key={room.id} value={room.id}>
                {room.name}
              </option>
            ))}
          </select>
        </label>
        {triggers.length === 0 ? (
          <p>该房间还没有触发器。</p>
        ) : (
          <ul className="workflows-list">
            {triggers.map((trigger) => (
              <li className="workflows-row" key={trigger.id}>
                <div className="workflows-row-main">
                  <strong>{trigger.name}</strong>
                  <small>
                    {trigger.workflowName} v{trigger.version} · 最近触发{" "}
                    {formatTime(trigger.lastTriggeredAt)}
                  </small>
                </div>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm danger-text"
                  disabled={pending}
                  onClick={() => removeTrigger(trigger)}
                >
                  删除
                </button>
              </li>
            ))}
          </ul>
        )}

        <h3 className="card-title">新建触发器</h3>
        <label className="field">
          <span>名称</span>
          <input
            value={triggerName}
            onChange={(event) => setTriggerName(event.target.value)}
          />
        </label>
        <label className="field">
          <span>工作流</span>
          <select
            value={triggerWorkflow}
            onChange={(event) => setTriggerWorkflow(event.target.value)}
          >
            {validDefinitions.length === 0 && <option value="">无可用工作流</option>}
            {validDefinitions.map((definition) => (
              <option key={definition.name} value={definition.name}>
                {definition.name} v{definition.version}
              </option>
            ))}
          </select>
        </label>
        <button
          type="button"
          className="btn btn-primary btn-sm"
          disabled={
            pending ||
            triggerName.trim() === "" ||
            triggerWorkflow === "" ||
            triggerRoomId === null
          }
          onClick={createTrigger}
        >
          创建触发器
        </button>
      </section>
    </div>
  );
}
