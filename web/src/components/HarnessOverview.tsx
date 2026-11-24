import type { HarnessKind } from "@moon/shared";
import type { HarnessCapabilityState } from "../harnessCapabilities";
import { capabilityLabels } from "../harnessCapabilities";
import type { HarnessCatalogState } from "../harnessCatalog";
import {
  BUILTIN_HARNESSES,
  HARNESS_STATUS_LABELS,
  catalogStatusText,
} from "../harnessCatalog";

interface HarnessOverviewProps {
  /** 按 harness kind 索引的模型目录状态；缺失按“读取中”展示。 */
  states: Record<string, HarnessCatalogState>;
  /** 当前 ACP 注册表条目数；由页面从注册表组件回调更新。 */
  acpCount: number;
  /** 运行时能力声明读取态；与模型目录独立。 */
  capabilityState: HarnessCapabilityState;
}

/** 卡片上的能力标签：读取中与失败都如实说明，不伪造能力。 */
function declaredLabels(
  kind: HarnessKind,
  state: HarnessCapabilityState,
): string[] {
  if (state.status === "loading") {
    return ["能力声明读取中…"];
  }
  if (state.status === "error") {
    return [`能力声明读取失败：${state.message}`];
  }
  const entry = state.list.builtin.find((item) => item.kind === kind);
  if (entry === undefined) {
    return ["能力声明缺失"];
  }
  const labels = capabilityLabels(entry.capabilities);
  return labels.length === 0 ? ["未声明运行时能力"] : labels;
}

/** 内置 harness 概览卡片：静态元数据、目录状态与运行时能力声明。 */
export function HarnessOverview({
  states,
  acpCount,
  capabilityState,
}: HarnessOverviewProps) {
  return (
    <section
      className="card harness-overview"
      aria-labelledby="builtin-harness-title"
    >
      <header className="harness-section-head">
        <h2 className="card-title" id="builtin-harness-title">
          内置 harness
        </h2>
        <p className="field-hint">
          状态来自本机 harness 配置与 ACP 注册表；能力声明与模型目录为只读读取。
        </p>
      </header>

      <ul className="harness-grid" aria-label="内置 harness 列表">
        {BUILTIN_HARNESSES.map((info) => {
          const modelHint =
            info.kind === "acp"
              ? `注册表 ${acpCount} 个 agent；${catalogStatusText(info, undefined)}`
              : catalogStatusText(info, states[info.kind]);
          return (
            <li key={info.kind} className="harness-card">
              <div className="harness-card-head">
                <h3 className="harness-card-name">{info.label}</h3>
                <span
                  className={`badge harness-badge is-${info.status}`}
                  title={`运行状态：${HARNESS_STATUS_LABELS[info.status]}`}
                >
                  {HARNESS_STATUS_LABELS[info.status]}
                </span>
              </div>
              <p className="harness-card-transport">{info.transport}</p>
              <div className="harness-capability-list">
                {declaredLabels(info.kind, capabilityState).map((label) => (
                  <span key={label} className="harness-capability">
                    {label}
                  </span>
                ))}
              </div>
              {info.kind === "acp" && capabilityState.status === "ready" && (
                <p className="field-hint">ACP 能力逐 agent 以探测结果为准。</p>
              )}
              <p className="field-hint harness-card-model">{modelHint}</p>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
