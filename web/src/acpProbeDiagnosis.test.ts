import { describe, expect, it } from "vitest";
import { diagnoseProbeError } from "./acpProbeDiagnosis";

describe("diagnoseProbeError", () => {
  it("超时：中文超时文案与英文 timeout 都归类为 timeout", () => {
    expect(diagnoseProbeError("ACP 能力探测超过 120 秒未完成，已终止").kind).toBe(
      "timeout",
    );
    expect(diagnoseProbeError("ACP probe timed out after 120s").kind).toBe(
      "timeout",
    );
  });

  it("认证：大小写混排与后端追加的认证方式都归类为 auth", () => {
    const diagnosis = diagnoseProbeError(
      "创建 ACP 探测会话失败：AUTHENTICATION REQUIRED；可用认证方式：API key",
    );
    expect(diagnosis.kind).toBe("auth");
    expect(diagnosis.title).toBe("需要先登录");
    expect(diagnosis.suggestion).toContain("登录");
  });

  it("git-bash：缺少 git-bash 的错误给出环境变量建议", () => {
    const diagnosis = diagnoseProbeError(
      "创建 ACP 探测会话失败：Claude Code on Windows requires git-bash (https://git-scm.com/downloads/win)",
    );
    expect(diagnosis.kind).toBe("gitBash");
    expect(diagnosis.suggestion).toContain("CLAUDE_CODE_GIT_BASH_PATH");
  });

  it("废弃包：deprecated 与 replaced by 优先于启动类匹配", () => {
    const diagnosis = diagnoseProbeError(
      "npm warn deprecated @zed-industries/codex-acp@0.16.0: This package has been replaced by @agentclientprotocol/codex-acp",
    );
    expect(diagnosis.kind).toBe("deprecated");
    expect(diagnosis.title).toBe("包已废弃");
  });

  it("上游停用：no longer supported 与 migrate to 归为 upstream", () => {
    const diagnosis = diagnoseProbeError(
      "This client is no longer supported for Gemini Code Assist for individuals. To continue using Gemini, please migrate to the Antigravity suite of products",
    );
    expect(diagnosis.kind).toBe("upstream");
    expect(diagnosis.title).toBe("上游已停止支持");
  });

  it("启动失败：transport closed 不误判为认证或废弃", () => {
    const diagnosis = diagnoseProbeError("ACP initialize 失败：Incoming transport closed");
    expect(diagnosis.kind).toBe("startup");
  });

  it("未知：标题回退原始错误并截断到 80 字", () => {
    const diagnosis = diagnoseProbeError("agent 返回了无法识别的错误");
    expect(diagnosis.kind).toBe("unknown");
    expect(diagnosis.title).toBe("agent 返回了无法识别的错误");

    const long = "错".repeat(100);
    const truncated = diagnoseProbeError(long);
    expect(truncated.kind).toBe("unknown");
    expect(truncated.title).toHaveLength(81);
    expect(truncated.title.endsWith("…")).toBe(true);
  });
});
