import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import {
  AcpCapabilityDetail,
  currentModelName,
  formatProbedAt,
} from "./acpCapabilityDetail";

const probed = {
  models: [
    { value: "default", name: "default" },
    { value: "opus", name: "Opus" },
  ],
  modes: [
    { id: "default", name: "Default" },
    { id: "acceptEdits", name: "Accept Edits" },
  ],
  currentModelId: "opus",
  currentModeId: "acceptEdits",
  configOptions: [],
  loadSession: true,
  nativeSystemPrompt: false,
  authMethods: [],
};

describe("AcpCapabilityDetail", () => {
  it("已探测：渲染条目名、返回按钮、两组 chips 与探测时间", () => {
    const html = renderToStaticMarkup(
      <AcpCapabilityDetail
        name="Claude ACP"
        capability={probed}
        probedAt={1_700_000_000_000}
        probeError={null}
        onBack={() => {}}
      />,
    );

    expect(html).toContain("Claude ACP");
    expect(html).toContain("返回列表");
    expect(html).toContain("capability-chip");
    expect(html).toContain("is-current");
    expect(html).toContain("当前");
    // 模型与权限模式各高亮当前项：任一映射失效时高亮数量会退化。
    expect((html.match(/capability-chip is-current/g) ?? []).length).toBe(2);
    expect(html).toMatch(
      /class="capability-chip is-current">Accept Edits<span class="capability-current-tag">当前<\/span>/,
    );
    expect(html).toContain("探测时间：");
    expect(html).toContain("恢复会话：支持；原生系统提示：不支持");
    expect(html).toContain("当前模型：Opus");
    expect(html).toContain("认证方式未声明");
    expect(html).not.toContain("尚未探测");
  });

  it("当前模型名称：命中 value 取 name，找不到回退 value，未声明返回 null", () => {
    expect(currentModelName(probed)).toBe("Opus");
    expect(
      currentModelName({ ...probed, currentModelId: "mystery-model" }),
    ).toBe("mystery-model");
    expect(currentModelName({ ...probed, currentModelId: null })).toBeNull();
  });

  it("认证方式：按宣告名称展示，空数组显示未声明", () => {
    const html = renderToStaticMarkup(
      <AcpCapabilityDetail
        name="Gemini"
        capability={{
          ...probed,
          authMethods: [
            {
              id: "oauth-personal",
              name: "Log in with Google",
              kind: "agent",
              description: null,
              args: [],
              env: {},
              loginCommand: null,
            },
            {
              id: "gemini-api-key",
              name: "Gemini API key",
              kind: "terminal",
              description: null,
              args: [],
              env: {},
              loginCommand: "gemini login",
            },
          ],
        }}
        probedAt={1_700_000_000_000}
        probeError={null}
        onBack={() => {}}
      />,
    );
    expect(html).toContain(
      "认证方式：Log in with Google、Gemini API key",
    );
  });

  it("重新检测：探测中禁用并显示进行中，未探测中显示可点击文案", () => {
    const idle = renderToStaticMarkup(
      <AcpCapabilityDetail
        name="X"
        capability={probed}
        probedAt={1_700_000_000_000}
        probeError={null}
        onProbe={() => {}}
        onBack={() => {}}
      />,
    );
    expect(idle).toContain("重新检测");
    expect(idle).not.toContain("检测中…");

    const busy = renderToStaticMarkup(
      <AcpCapabilityDetail
        name="X"
        capability={probed}
        probedAt={1_700_000_000_000}
        probeError={null}
        onProbe={() => {}}
        probing={true}
        onBack={() => {}}
      />,
    );
    expect(busy).toContain("检测中…");
    expect(busy).toMatch(/<button[^>]*disabled=""[^>]*>检测中…/);
  });

  it("未探测：渲染占位文案且无 chips", () => {
    const html = renderToStaticMarkup(
      <AcpCapabilityDetail
        name="Smoke ACP"
        capability={null}
        probedAt={null}
        probeError={null}
        onBack={() => {}}
      />,
    );

    expect(html).toContain("尚未探测模型与权限模式");
    expect(html).not.toContain("capability-chip");
    expect(html).toContain("Smoke ACP");
  });

  it("探测错误以 role=alert 展示；无错误时不渲染错误区", () => {
    const withError = renderToStaticMarkup(
      <AcpCapabilityDetail
        name="X"
        capability={null}
        probedAt={null}
        probeError="ACP initialize 失败"
        onBack={() => {}}
      />,
    );
    expect(withError).toContain("role=\"alert\"");
    expect(withError).toContain("ACP initialize 失败");

    const withoutError = renderToStaticMarkup(
      <AcpCapabilityDetail
        name="X"
        capability={null}
        probedAt={null}
        probeError={null}
        onBack={() => {}}
      />,
    );
    expect(withoutError).not.toContain("role=\"alert\"");
  });

  it("原生系统提示与恢复会话按宣告值展示", () => {
    const html = renderToStaticMarkup(
      <AcpCapabilityDetail
        name="Codex ACP"
        capability={{ ...probed, loadSession: false, nativeSystemPrompt: true }}
        probedAt={1_700_000_000_000}
        probeError={null}
        onBack={() => {}}
      />,
    );

    expect(html).toContain("恢复会话：不支持；原生系统提示：支持");
  });

  it("formatProbedAt：null 为「未知」，时间戳为本地文本", () => {
    expect(formatProbedAt(null)).toBe("未知");
    expect(formatProbedAt(0)).not.toBe("未知");
  });

  it("探测成功时登录引导常驻；认证方式为空不渲染", () => {
    const authMethod = {
      id: "qodercli-login",
      name: "Use qodercli login",
      kind: "agent" as const,
      description: null,
      args: [],
      env: {},
      loginCommand: "npx.cmd login",
    };
    // 探测成功（probeError=null）不再隐藏入口：过期时可主动登录。
    const probedOk = renderToStaticMarkup(
      <AcpCapabilityDetail
        name="Qoder CLI"
        harnessId={7}
        authMethods={[authMethod]}
        capability={probed}
        probedAt={1_700_000_000_000}
        probeError={null}
        onBack={() => {}}
      />,
    );
    expect(probedOk).toContain("选择一种方式完成登录");
    expect(probedOk).toContain("打开终端登录");
    expect(probedOk).not.toContain("role=\"alert\"");

    const emptyMethods = renderToStaticMarkup(
      <AcpCapabilityDetail
        name="Qoder CLI"
        harnessId={7}
        authMethods={[]}
        capability={null}
        probedAt={null}
        probeError="创建 ACP 探测会话失败：Authentication required"
        onBack={() => {}}
      />,
    );
    expect(emptyMethods).not.toContain("打开终端登录");

    // 没有条目 id 时无法发起认证请求，不出引导。
    const missingHarnessId = renderToStaticMarkup(
      <AcpCapabilityDetail
        name="Qoder CLI"
        authMethods={[authMethod]}
        capability={null}
        probedAt={null}
        probeError={null}
        onBack={() => {}}
      />,
    );
    expect(missingHarnessId).not.toContain("打开终端登录");
  });

  it("认证类探测失败时引导卡与警示并存（回归）", () => {
    const authMethod = {
      id: "qodercli-login",
      name: "Use qodercli login",
      kind: "agent" as const,
      description: null,
      args: [],
      env: {},
      loginCommand: "npx.cmd login",
    };
    const html = renderToStaticMarkup(
      <AcpCapabilityDetail
        name="Qoder CLI"
        harnessId={7}
        authMethods={[authMethod]}
        capability={null}
        probedAt={null}
        probeError="创建 ACP 探测会话失败：Authentication required"
        onBack={() => {}}
      />,
    );
    expect(html).toContain("role=\"alert\"");
    expect(html).toContain("打开终端登录");
    expect(html).toContain("我已登录，重新检测");
  });
});
