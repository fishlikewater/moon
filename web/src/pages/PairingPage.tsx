import { useState } from "react";
import { useNavigate } from "react-router-dom";
import type { RemoteScope } from "@moon/shared";
import { api, errorMessage } from "../api/client";
import {
  clearDeviceToken,
  deviceInfo,
  deviceToken,
  setDeviceSession,
} from "../runtime";

const SCOPE_LABELS: Record<RemoteScope, string> = {
  read_only: "只读",
  operable: "可操作",
  full: "完全访问",
};

/**
 * 远程浏览器配对页。
 *
 * 配对成功后设备令牌与摘要持久化到 localStorage；刷新或重开浏览器仍保持
 * 登录，直到主动退出或设备在本机被撤销。桌面端不会走到这个页面。
 */
export default function PairingPage() {
  const navigate = useNavigate();
  const [paired, setPaired] = useState(() => deviceToken() !== null);
  const [info] = useState(() => deviceInfo());
  const [name, setName] = useState("");
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      const result = await api.remote.pair(code.trim(), name.trim());
      setDeviceSession(result.token, result.device);
      navigate("/");
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  };

  if (paired) {
    return (
      <main className="pair-page">
        <section className="pair-card" aria-label="远程配对">
          <h1>此浏览器已配对</h1>
          {info === null ? (
            <p className="pair-hint">设备令牌已保存在此浏览器。</p>
          ) : (
            <p className="pair-hint">
              {`已配对设备：${info.name}（${SCOPE_LABELS[info.scope]}）。关闭浏览器后仍保持登录，直到退出配对或在本机撤销。`}
            </p>
          )}
          <div className="pair-actions">
            <button
              type="button"
              className="btn btn-primary"
              onClick={() => navigate("/")}
            >
              进入 Moon
            </button>
            <button
              type="button"
              className="btn btn-secondary"
              onClick={() => {
                clearDeviceToken();
                setPaired(false);
              }}
            >
              退出配对
            </button>
          </div>
        </section>
      </main>
    );
  }

  return (
    <main className="pair-page">
      <section className="pair-card" aria-label="远程配对">
        <h1>配对这台设备</h1>
        <p className="pair-hint">
          在 Moon 本机设置中生成 6 位配对码，输入后即可在这台设备访问。
        </p>
        <form
          className="pair-form"
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}
        >
          <label>
            设备名称
            <input
              value={name}
              onChange={(event) => setName(event.target.value)}
              placeholder="例如：客厅平板"
              autoComplete="off"
            />
          </label>
          <label>
            配对码
            <input
              value={code}
              onChange={(event) =>
                setCode(event.target.value.replace(/\D/g, "").slice(0, 6))
              }
              inputMode="numeric"
              autoComplete="one-time-code"
              placeholder="6 位数字"
            />
          </label>
          <button
            type="submit"
            className="btn btn-primary"
            disabled={busy || name.trim() === "" || code.length !== 6}
          >
            {busy ? "配对中…" : "配对"}
          </button>
        </form>
        {error !== null && (
          <p className="banner error" role="alert">
            {error}
          </p>
        )}
      </section>
    </main>
  );
}
