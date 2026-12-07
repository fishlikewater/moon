import { useCallback, useEffect, useState } from "react";
import type {
  PairingCode,
  RemoteDevice,
  RemoteScope,
  RemoteServerStatus,
} from "@moon/shared";
import { api, errorMessage } from "../api/client";
import { isDesktopShell } from "../desktopShell";
import { SETTINGS_LIMITS } from "../settingsView";
import { Dialog } from "./ui/Dialog";

const SCOPE_OPTIONS: ReadonlyArray<{ value: RemoteScope; label: string }> = [
  { value: "read_only", label: "只读" },
  { value: "operable", label: "可操作" },
  { value: "full", label: "完全访问" },
];

function scopeLabel(scope: RemoteScope): string {
  return SCOPE_OPTIONS.find((option) => option.value === scope)?.label ?? scope;
}

function formatTime(epochMs: number): string {
  return new Date(epochMs).toLocaleString("zh-CN", { hour12: false });
}

interface RemoteAccessPanelProps {
  enabled: boolean;
  port: string;
  portError?: string;
  disabled: boolean;
  /** 保存成功后变化，触发状态与设备列表刷新。 */
  refreshKey: number | null;
  onEnabledChange: (enabled: boolean) => void;
  onPortChange: (port: string) => void;
}

/**
 * 远程访问面板：开关与端口随设置表单保存，运行状态与设备管理走独立接口。
 * 只有桌面壳能管理；远程浏览器打开设置页时不渲染也不请求 Host-only 接口。
 */
export default function RemoteAccessPanel({
  enabled,
  port,
  portError,
  disabled,
  refreshKey,
  onEnabledChange,
  onPortChange,
}: RemoteAccessPanelProps) {
  const desktop = isDesktopShell();
  const [status, setStatus] = useState<RemoteServerStatus | null>(null);
  const [devices, setDevices] = useState<RemoteDevice[] | null>(null);
  const [pairing, setPairing] = useState<PairingCode | null>(null);
  const [scope, setScope] = useState<RemoteScope>("read_only");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const [revoking, setRevoking] = useState<RemoteDevice | null>(null);
  const [confirmName, setConfirmName] = useState("");

  const load = useCallback(async () => {
    if (!desktop) {
      return;
    }
    try {
      const [server, list] = await Promise.all([
        api.remote.server(),
        api.remote.listDevices(),
      ]);
      setStatus(server);
      setDevices(list);
      setError(null);
    } catch (cause) {
      setError(errorMessage(cause));
    }
  }, [desktop]);

  useEffect(() => {
    void load();
  }, [load, refreshKey]);

  useEffect(() => {
    if (pairing === null) {
      return;
    }
    const timer = window.setInterval(() => setNow(Date.now()), 1_000);
    return () => window.clearInterval(timer);
  }, [pairing]);

  const createPairing = async () => {
    setBusy(true);
    setError(null);
    try {
      setPairing(await api.remote.createPairing(scope));
      setNow(Date.now());
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  };

  const revoke = async (id: number) => {
    setBusy(true);
    setError(null);
    try {
      await api.remote.revokeDevice(id);
      setDevices((current) => current?.filter((device) => device.id !== id) ?? null);
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  };

  const openRevoke = (device: RemoteDevice) => {
    setRevoking(device);
    setConfirmName("");
  };

  const closeRevoke = () => {
    setRevoking(null);
    setConfirmName("");
  };

  const confirmRevoke = async () => {
    if (revoking === null || confirmName.trim() !== revoking.name) {
      return;
    }
    const id = revoking.id;
    closeRevoke();
    await revoke(id);
  };

  if (!desktop) {
    return null;
  }

  const remainingSeconds =
    pairing === null
      ? 0
      : Math.max(0, Math.ceil((pairing.expiresAt - now) / 1_000));
  const running = status?.running === true;

  return (
    <section className="card settings-card remote-card" aria-labelledby="settings-remote">
      <h2 className="card-title" id="settings-remote">
        远程访问
      </h2>
      <p className="settings-note">
        开启后以自签名 HTTPS 监听局域网；远程浏览器先接受证书，再用配对码接入。
        主令牌只在本机有效，远程入口只接受设备令牌。
      </p>

      <label className="settings-check">
        <input
          type="checkbox"
          checked={enabled}
          disabled={disabled}
          onChange={(event) => onEnabledChange(event.target.checked)}
        />
        <span>允许局域网远程访问（仅 HTTPS）</span>
      </label>

      <label className="field remote-port-field">
        <span className="field-label">监听端口</span>
        <input
          type="number"
          min={SETTINGS_LIMITS.remoteAccessPort.min}
          max={SETTINGS_LIMITS.remoteAccessPort.max}
          value={port}
          disabled={disabled}
          onChange={(event) => onPortChange(event.target.value)}
          aria-invalid={portError !== undefined}
        />
        {portError !== undefined ? (
          <span className="field-error">{portError}</span>
        ) : (
          <span className="field-hint">
            {SETTINGS_LIMITS.remoteAccessPort.min}–
            {SETTINGS_LIMITS.remoteAccessPort.max}；保存后立即生效。
          </span>
        )}
      </label>

      <div className="remote-status" role="status">
        <span className={`remote-badge ${running ? "is-on" : "is-off"}`}>
          {status === null
            ? "读取中…"
            : running
              ? "运行中"
              : enabled
                ? "未运行"
                : "已关闭"}
        </span>
        {status?.error !== null && status?.error !== undefined && (
          <span className="field-error">{status.error}</span>
        )}
      </div>

      {running && (
        <dl className="remote-details">
          <div>
            <dt>访问地址</dt>
            <dd>
              {status.addresses.map((address) => (
                <code key={address}>{address}</code>
              ))}
            </dd>
          </div>
          <div>
            <dt>证书指纹</dt>
            <dd>
              <code className="remote-fingerprint">{status.fingerprint}</code>
            </dd>
          </div>
          <div>
            <dt>证书到期</dt>
            <dd>{status.notAfter}</dd>
          </div>
        </dl>
      )}

      <div className="remote-pairing">
        <h3 className="card-title remote-subtitle">配对设备</h3>
        <div className="remote-pairing-actions">
          <label className="field">
            <span className="field-label">新设备权限</span>
            <select
              value={scope}
              disabled={disabled || busy}
              onChange={(event) => setScope(event.target.value as RemoteScope)}
            >
              {SCOPE_OPTIONS.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </select>
          </label>
          <button
            type="button"
            className="btn btn-secondary"
            disabled={disabled || busy || !running}
            onClick={() => void createPairing()}
          >
            生成配对码
          </button>
        </div>
        {pairing !== null && (
          <div className="remote-code" role="status">
            <span className="remote-code-value">{pairing.code}</span>
            <span className="field-hint">
              {remainingSeconds > 0
                ? `${remainingSeconds} 秒内有效，一次性使用`
                : "已过期，请重新生成"}
            </span>
          </div>
        )}
      </div>

      <div className="remote-devices">
        <h3 className="card-title remote-subtitle">已配对设备</h3>
        {devices === null ? (
          <span className="field-hint">读取中…</span>
        ) : devices.length === 0 ? (
          <span className="field-hint">还没有设备配对。</span>
        ) : (
          <ul className="remote-device-list">
            {devices.map((device) => (
              <li key={device.id}>
                <span className="remote-device-name">{device.name}</span>
                <span className="remote-badge is-off">{scopeLabel(device.scope)}</span>
                <span className="field-hint">
                  {device.lastSeenAt === null
                    ? "尚未访问"
                    : `最近访问 ${formatTime(device.lastSeenAt)}`}
                </span>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  disabled={busy}
                  onClick={() => openRevoke(device)}
                >
                  撤销
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>

      {error !== null && (
        <div className="settings-banner is-error" role="alert">
          {error}
        </div>
      )}

      <Dialog
        open={revoking !== null}
        title="撤销设备"
        onClose={closeRevoke}
        footer={
          <>
            <button
              type="button"
              className="btn btn-danger"
              disabled={
                busy ||
                revoking === null ||
                confirmName.trim() !== revoking.name
              }
              onClick={() => void confirmRevoke()}
            >
              撤销设备
            </button>
            <button
              type="button"
              className="btn btn-secondary"
              onClick={closeRevoke}
            >
              取消
            </button>
          </>
        }
      >
        {revoking !== null && (
          <>
            <p className="settings-note">
              撤销后「{revoking.name}」需要重新配对才能访问，此操作无法撤销。
            </p>
            <label className="field">
              <span className="field-label">输入设备名确认</span>
              <input
                className="input"
                value={confirmName}
                placeholder={revoking.name}
                onChange={(event) => setConfirmName(event.target.value)}
              />
            </label>
          </>
        )}
      </Dialog>
    </section>
  );
}
