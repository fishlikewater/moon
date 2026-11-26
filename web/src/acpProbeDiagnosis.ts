/**
 * 探测失败诊断：把后端原始错误归类为可执行的标题与建议。
 *
 * 后端错误文本来自各 agent 的 SDK 与进程 stderr，长度与结构不可控；
 * 这里只做展示层归因，不改变落库文本与错误契约。
 */

/** 探测失败类别；未知类保留原始错误作为标题。 */
export type ProbeDiagnosisKind =
  | "timeout"
  | "auth"
  | "gitBash"
  | "deprecated"
  | "upstream"
  | "startup"
  | "unknown";

/** 标题与建议均为界面文案，进入构建期 i18n 提取。 */
export interface ProbeDiagnosis {
  kind: ProbeDiagnosisKind;
  title: string;
  suggestion: string;
}

/** 未知错误标题的最大长度，超出补省略号。 */
const UNKNOWN_TITLE_LIMIT = 80;

function truncateTitle(text: string): string {
  const trimmed = text.trim();
  if (trimmed.length <= UNKNOWN_TITLE_LIMIT) {
    return trimmed;
  }
  return `${trimmed.slice(0, UNKNOWN_TITLE_LIMIT)}…`;
}

/**
 * 归类顺序：超时 → git-bash → 认证 → 废弃包 → 上游停用 → 启动/网络 → 未知。
 *
 * 顺序有语义：`Authentication required` 同时含 auth 与 required，必须先于
 * 启动类匹配；`no longer supported ... migrate to ...` 属于上游停用，
 * 不能被 deprecated 抢走（deprecated 只匹配明确的 deprecated/replaced by）。
 */
export function diagnoseProbeError(message: string): ProbeDiagnosis {
  const text = message.trim();
  const lower = text.toLowerCase();

  if (/未完成|timed? ?out|timeout/.test(lower)) {
    return {
      kind: "timeout",
      title: "探测超时",
      suggestion:
        "首次运行可能正在下载依赖，请重试一次；仍失败时手动运行该命令检查网络与 npm 源。",
    };
  }
  if (/git-bash|git bash/.test(lower)) {
    return {
      kind: "gitBash",
      title: "缺少 git-bash",
      suggestion:
        "Windows 上该 agent 需要 git-bash：改用注册表中的新官方包，或在环境变量填 CLAUDE_CODE_GIT_BASH_PATH=<Git>/bin/bash.exe。",
    };
  }
  if (
    /authentication|authenticate|auth required|login required|需要.*登录|请先登录|未登录|可用认证方式/.test(
      lower,
    )
  ) {
    return {
      kind: "auth",
      title: "需要先登录",
      suggestion: "在该 agent 的 CLI 中完成登录或配置 API Key 后重新检测。",
    };
  }
  if (/deprecated|has been replaced by|replaced by @/.test(lower)) {
    return {
      kind: "deprecated",
      title: "包已废弃",
      suggestion:
        "改用 ACP 注册表中的新条目，或在条目上点击迁移到新官方包。",
    };
  }
  if (/no longer supported|migrate to|迁移到/.test(lower)) {
    return {
      kind: "upstream",
      title: "上游已停止支持",
      suggestion:
        "该 agent 的提供方已停止对当前客户端的支持，请改用其推荐产品或注册表中的替代条目。",
    };
  }
  if (
    /transport closed|error: spawn|enoent|econn|network|连接失败|无法启动/.test(
      lower,
    )
  ) {
    return {
      kind: "startup",
      title: "启动或网络失败",
      suggestion:
        "确认命令与参数可手动运行、Node 与 npm 可用，并检查网络后重试。",
    };
  }
  return {
    kind: "unknown",
    title: truncateTitle(text) || "探测失败",
    suggestion: "展开原始错误查看详情；修复后重新检测。",
  };
}
