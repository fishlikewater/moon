import { useCallback, useEffect, useRef, useState } from "react";
import type { DiagnosticsCounts, DiagnosticsResponse } from "@moon/shared";
import { api, errorMessage } from "../api/client";
import { ListSkeleton } from "../components/layout/ListSkeleton";
import { PageHeader } from "../components/layout/PageHeader";

/** 诊断页轮询节奏；比收件箱更密，便于观察运行与队列计数。 */
const REFRESH_INTERVAL_MS = 10_000;

const COUNT_ROWS: ReadonlyArray<{
  key: keyof DiagnosticsCounts;
  label: string;
}> = [
  { key: "agents", label: "智能体" },
  { key: "rooms", label: "房间" },
  { key: "archivedRooms", label: "已归档房间" },
  { key: "messages", label: "消息" },
  { key: "sessions", label: "会话" },
  { key: "tasks", label: "任务" },
  { key: "workflowRuns", label: "工作流运行" },
  { key: "agentRuns", label: "智能体运行" },
  { key: "queueJobs", label: "队列任务" },
  { key: "pendingInteractions", label: "待处理交互" },
  { key: "orphanedInteractions", label: "孤立交互" },
];

/** 字节数 → 简短可读大小；0 或非法值按 0 B 展示。 */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return "0 B";
  }
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const digits = unit === 0 || value >= 100 ? 0 : 1;
  return `${Number(value.toFixed(digits))} ${units[unit]}`;
}

/** 毫秒 → 天/小时/分/秒；取整到秒，最多展示两级单位。 */
export function formatDuration(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const days = Math.floor(total / 86_400);
  const hours = Math.floor((total % 86_400) / 3_600);
  const minutes = Math.floor((total % 3_600) / 60);
  const seconds = total % 60;
  if (days > 0) {
    return `${days} 天 ${hours} 小时`;
  }
  if (hours > 0) {
    return `${hours} 小时 ${minutes} 分`;
  }
  if (minutes > 0) {
    return `${minutes} 分 ${seconds} 秒`;
  }
  return `${seconds} 秒`;
}

export function formatStartedAt(epochMs: number): string {
  return new Date(epochMs).toLocaleString("zh-CN", { hour12: false });
}

/**
 * 诊断页：只读展示本进程与本地数据库指标，挂载即加载并按固定间隔刷新。
 *
 * 远程设备会被服务端拒绝；失败时保留上一次快照并显示错误。
 */
export default function DiagnosticsPage() {
  const [data, setData] = useState<DiagnosticsResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const mountedRef = useRef(true);

  const load = useCallback(async (): Promise<void> => {
    setLoading(true);
    try {
      const snapshot = await api.diagnostics.get();
      if (mountedRef.current) {
        setData(snapshot);
        setError(null);
      }
    } catch (cause) {
      if (mountedRef.current) {
        setError(errorMessage(cause));
      }
    } finally {
      if (mountedRef.current) {
        setLoading(false);
      }
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    void load();
    const timer = window.setInterval(() => {
      void load();
    }, REFRESH_INTERVAL_MS);
    return () => {
      mountedRef.current = false;
      window.clearInterval(timer);
    };
  }, [load]);

  const remote = data?.remoteServer ?? null;

  return (
    <div className="page">
      <PageHeader
        title="诊断"
        subtitle="本机运行状态与数据库指标；数据只来自本进程与本地数据库。"
        actions={
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            disabled={loading}
            onClick={() => void load()}
          >
            刷新
          </button>
        }
      />

      {error !== null && (
        <p className="banner error" role="alert">
          {error}
        </p>
      )}

      {data === null ? (
        loading ? <ListSkeleton variant="task" count={3} /> : null
      ) : (
        <div className="usage-grid">
          <section className="usage-card" aria-label="运行时">
            <h2>运行时</h2>
            <table className="usage-table">
              <tbody>
                <tr>
                  <th scope="row">版本</th>
                  <td>{data.version}</td>
                </tr>
                <tr>
                  <th scope="row">启动时间</th>
                  <td>{formatStartedAt(data.startedAt)}</td>
                </tr>
                <tr>
                  <th scope="row">运行时长</th>
                  <td>{formatDuration(data.uptimeMs)}</td>
                </tr>
              </tbody>
            </table>
          </section>

          <section className="usage-card" aria-label="数据库">
            <h2>数据库</h2>
            <table className="usage-table">
              <tbody>
                <tr>
                  <th scope="row">数据目录</th>
                  <td>{data.storageRoot}</td>
                </tr>
                <tr>
                  <th scope="row">数据库路径</th>
                  <td>{data.dbPath ?? "内存数据库"}</td>
                </tr>
                <tr>
                  <th scope="row">数据库大小</th>
                  <td>{formatBytes(data.dbBytes)}</td>
                </tr>
                <tr>
                  <th scope="row">迁移版本</th>
                  <td>{data.schemaVersion}</td>
                </tr>
              </tbody>
            </table>
          </section>

          <section className="usage-card" aria-label="数据计数">
            <h2>数据计数</h2>
            <table className="usage-table">
              <thead>
                <tr>
                  <th scope="col">指标</th>
                  <th scope="col">数量</th>
                </tr>
              </thead>
              <tbody>
                {COUNT_ROWS.map((row) => (
                  <tr key={row.key}>
                    <th scope="row">{row.label}</th>
                    <td>{data.counts[row.key]}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </section>

          <section className="usage-card" aria-label="远程监听">
            <h2>远程监听</h2>
            {remote === null ? (
              <p className="muted small">当前装配未启用远程监听。</p>
            ) : (
              <table className="usage-table">
                <tbody>
                  <tr>
                    <th scope="row">状态</th>
                    <td>{remote.running ? "运行中" : "已停止"}</td>
                  </tr>
                  <tr>
                    <th scope="row">端口</th>
                    <td>{remote.port ?? "—"}</td>
                  </tr>
                  <tr>
                    <th scope="row">地址</th>
                    <td>
                      {remote.addresses.length === 0
                        ? "—"
                        : remote.addresses.join("、")}
                    </td>
                  </tr>
                  <tr>
                    <th scope="row">上次错误</th>
                    <td>{remote.error ?? "无"}</td>
                  </tr>
                </tbody>
              </table>
            )}
          </section>
        </div>
      )}
    </div>
  );
}
