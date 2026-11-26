import { diagnoseProbeError } from "../acpProbeDiagnosis";

interface AcpProbeErrorHintProps {
  /** 后端探测错误原文；空字符串不渲染分类建议。 */
  message: string;
}

/**
 * 探测失败提示：先给分类标题与可执行建议，原始错误放在可展开区域。
 *
 * 后端落库已截断到 200 字；展开区域展示调用方拿到的完整文本。
 */
export function AcpProbeErrorHint({ message }: AcpProbeErrorHintProps) {
  const diagnosis = diagnoseProbeError(message);
  return (
    <div className="acp-probe-error">
      <p className="field-hint" role="alert">
        {diagnosis.title}
      </p>
      <p className="field-hint">{diagnosis.suggestion}</p>
      <details className="acp-probe-error-raw">
        <summary>查看原始错误</summary>
        <pre>{message}</pre>
      </details>
    </div>
  );
}
