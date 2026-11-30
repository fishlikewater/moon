import { useState } from "react";
import type { AcpAuthMethod, CustomHarness } from "@moon/shared";
import { api, errorMessage } from "../api/client";

interface AcpAuthGuideProps {
  harness: Pick<CustomHarness, "id" | "name" | "authMethods">;
  /** 用户确认已完成登录后重新探测。 */
  onRetryProbe: () => void;
  /** 客户端认证成功后的刷新回调。 */
  onAuthenticated: () => void;
}

interface BusyState {
  kind: "login" | "authenticate";
  methodId: string;
}

/**
 * 认证引导：只展示服务端派生的登录命令，不在前端拼命令或执行 shell。
 *
 * 「打开终端登录」由服务端以可见控制台运行命令；「尝试自动登录」走 ACP
 * authenticate，超时会提示改为终端登录。
 */
export function AcpAuthGuide({
  harness,
  onRetryProbe,
  onAuthenticated,
}: AcpAuthGuideProps) {
  const [busy, setBusy] = useState<BusyState | null>(null);
  const [error, setError] = useState<{ methodId: string; message: string } | null>(
    null,
  );
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [hint, setHint] = useState<string | null>(null);

  const copyCommand = async (method: AcpAuthMethod): Promise<void> => {
    if (method.loginCommand === null) {
      return;
    }
    try {
      await navigator.clipboard.writeText(method.loginCommand);
      setCopiedId(method.id);
    } catch (cause) {
      setError({ methodId: method.id, message: errorMessage(cause) });
    }
  };

  const openTerminal = async (method: AcpAuthMethod): Promise<void> => {
    setError(null);
    setHint(null);
    setBusy({ kind: "login", methodId: method.id });
    try {
      await api.customHarnesses.login(harness.id, method.id);
      setHint("已打开终端窗口，完成登录后点下方按钮重新检测。");
    } catch (cause) {
      setError({ methodId: method.id, message: errorMessage(cause) });
    } finally {
      setBusy(null);
    }
  };

  const authenticate = async (method: AcpAuthMethod): Promise<void> => {
    setError(null);
    setHint(null);
    setBusy({ kind: "authenticate", methodId: method.id });
    try {
      await api.customHarnesses.authenticate(harness.id, method.id);
      onAuthenticated();
    } catch (cause) {
      setError({ methodId: method.id, message: errorMessage(cause) });
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="acp-auth-guide">
      <p className="field-hint">选择一种方式完成登录：</p>
      <ul className="acp-auth-methods">
        {harness.authMethods.map((method) => (
          <li key={method.id} className="acp-auth-method">
            <div className="acp-auth-method-head">
              <span className="badge">
                {method.kind === "terminal" ? "终端" : "agent"}
              </span>
              <strong>{method.name}</strong>
            </div>
            {method.description !== null && (
              <p className="field-hint">{method.description}</p>
            )}
            {method.loginCommand !== null && (
              <div className="acp-auth-command">
                <code>{method.loginCommand}</code>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={() => void copyCommand(method)}
                >
                  {copiedId === method.id ? "已复制" : "复制登录命令"}
                </button>
              </div>
            )}
            <div className="acp-auth-actions">
              {method.loginCommand !== null && (
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={() => void openTerminal(method)}
                  disabled={busy !== null}
                >
                  {busy?.kind === "login" && busy.methodId === method.id
                    ? "正在打开…"
                    : "打开终端登录"}
                </button>
              )}
              {method.kind === "agent" && (
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={() => void authenticate(method)}
                  disabled={busy !== null}
                >
                  {busy?.kind === "authenticate" && busy.methodId === method.id
                    ? "登录中…"
                    : "尝试自动登录"}
                </button>
              )}
            </div>
            {error?.methodId === method.id && (
              <p className="field-hint" role="alert">
                {error.message}
              </p>
            )}
          </li>
        ))}
      </ul>
      {hint !== null && <p className="field-hint">{hint}</p>}
      <button
        type="button"
        className="btn btn-secondary btn-sm"
        onClick={onRetryProbe}
      >
        我已登录，重新检测
      </button>
    </div>
  );
}
