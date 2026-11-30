import type { AcpAuthMethod, AcpCapabilities } from "@moon/shared";
import { diagnoseProbeError } from "../acpProbeDiagnosis";
import { AcpAuthGuide } from "./AcpAuthGuide";
import { CapabilityChips } from "./acpCapabilityChips";
import { AcpProbeErrorHint } from "./AcpProbeErrorHint";

/** epoch 毫秒 → 本地时间文本；未探测为「未知」。 */
export function formatProbedAt(value: number | null): string {
  if (value === null) {
    return "未知";
  }
  return new Date(value).toLocaleString("zh-CN", { hour12: false });
}

/** 当前模型展示名：按 value 命中取 name，找不到回退 value，未声明返回 null。 */
export function currentModelName(capability: AcpCapabilities): string | null {
  const id = capability.currentModelId;
  if (id === null) {
    return null;
  }
  return capability.models.find((model) => model.value === id)?.name ?? id;
}

type CapabilityDetailProps = {
  name: string;
  /** 条目 id；与 authMethods 同时提供时渲染认证引导。 */
  harnessId?: number;
  /** 条目持久化的认证方式；失败时能力快照为空仍可引导。 */
  authMethods?: AcpAuthMethod[];
  capability: AcpCapabilities | null;
  probedAt: number | null;
  probeError: string | null;
  /** 提供时显示「重新检测」按钮；探测中由 probing 控制禁用。 */
  onProbe?: () => void;
  probing?: boolean;
  /** 客户端认证成功后的刷新回调。 */
  onAuthenticated?: () => void;
  onBack: () => void;
};

/** 探测能力详情视图：模型/权限 chips、认证方式、探测时间、重测与错误提示。 */
export function AcpCapabilityDetail({
  name,
  harnessId,
  authMethods = [],
  capability,
  probedAt,
  probeError,
  onProbe,
  probing = false,
  onAuthenticated,
  onBack,
}: CapabilityDetailProps) {
  const modelName = capability === null ? null : currentModelName(capability);
  return (
    <div className="acp-capability-detail">
      <header className="acp-capability-head">
        <button
          type="button"
          className="btn btn-secondary btn-sm"
          onClick={onBack}
        >
          返回列表
        </button>
        <h3 className="acp-capability-name">{name}</h3>
        {onProbe !== undefined && (
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            onClick={onProbe}
            disabled={probing}
          >
            {probing ? "检测中…" : "重新检测"}
          </button>
        )}
      </header>
      {probeError !== null && <AcpProbeErrorHint message={probeError} />}
      {probeError !== null &&
        harnessId !== undefined &&
        authMethods.length > 0 &&
        diagnoseProbeError(probeError).kind === "auth" && (
          <AcpAuthGuide
            harness={{ id: harnessId, name, authMethods }}
            onRetryProbe={() => onProbe?.()}
            onAuthenticated={() => onAuthenticated?.()}
          />
        )}
      {capability === null ? (
        <p className="field-hint">
          尚未探测模型与权限模式；运行仍使用 agent 默认值。
        </p>
      ) : (
        <div className="acp-harness-capabilities">
          <CapabilityChips
            label="模型"
            values={capability.models.map((model) => model.value)}
            currentValue={capability.currentModelId}
          />
          <CapabilityChips
            label="权限模式"
            values={capability.modes.map((mode) => mode.name)}
            currentValue={
              capability.modes.find(
                (mode) => mode.id === capability.currentModeId,
              )?.name ?? null
            }
          />
          {modelName === null ? (
            <p className="field-hint">默认模型未声明。</p>
          ) : (
            <p className="field-hint">{`当前模型：${modelName}`}</p>
          )}
          <p className="field-hint">
            {capability.authMethods.length === 0
              ? "认证方式未声明"
              : `认证方式：${capability.authMethods
                  .map((method) => method.name)
                  .join("、")}`}
          </p>
          <p className="field-hint">
            {`恢复会话：${capability.loadSession ? "支持" : "不支持"}；原生系统提示：${
              capability.nativeSystemPrompt ? "支持" : "不支持"
            }`}
          </p>
          <p className="field-hint">探测时间：{formatProbedAt(probedAt)}</p>
        </div>
      )}
    </div>
  );
}
