import { useState } from "react";
import { useNavigate } from "react-router-dom";
import { api, errorMessage } from "../api/client";
import { clearDeviceToken, deviceToken, setDeviceToken } from "../runtime";

/**
 * 远程浏览器配对页。
 *
 * 设备令牌只保存在当前标签页的 sessionStorage；配对成功后直接进入应用，
 * 关闭标签页再打开需要重新配对。桌面端不会走到这个页面（已有本机令牌）。
 */
export default function PairingPage() {
  const navigate = useNavigate();
  const [paired, setPaired] = useState(() => deviceToken() !== null);
  const [name, setName] = useState("");
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      const result = await api.remote.pair(code.trim(), name.trim());
      setDeviceToken(result.token);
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
          <p className="pair-hint">
            设备令牌只保存在当前标签页；关闭标签页后需要重新配对。
          </p>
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
              清除配对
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
