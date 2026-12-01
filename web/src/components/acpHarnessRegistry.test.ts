import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  PROBE_TIMEOUT_SECS,
  acpUsableFromItems,
  formatRelativeTime,
  nextAutoProbeTarget,
  resolveAcpAvailability,
  shouldAutoProbe,
} from "./AcpHarnessRegistry";
import { shouldShowOnboarding } from "./AcpOnboardingGuide";

const require = createRequire(import.meta.url);
const babel = require("@babel/core") as {
  parseSync: (code: string, options: object) => unknown;
  traverse: (ast: unknown, visitors: Record<string, unknown>) => void;
};

type CallArgument = { type: string; name?: string };
type CallNode = {
  callee?: {
    type: string;
    name?: string;
    computed?: boolean;
    property?: { name?: string };
  };
  arguments?: CallArgument[];
};

/** 解析源码里所有 `probe(...)` 与 `*.probe(...)` 的第二个实参，并记录本地 probe 的首个实参。 */
function probeCallArguments(file: string): {
  local: string[];
  localTargets: string[];
  api: string[];
} {
  const code = readFileSync(file, "utf8");
  const ast = babel.parseSync(code, {
    filename: file,
    configFile: false,
    babelrc: false,
    parserOpts: { sourceType: "module", plugins: ["jsx", "typescript"] },
  });
  const calls = {
    local: [] as string[],
    localTargets: [] as string[],
    api: [] as string[],
  };
  babel.traverse(ast, {
    CallExpression(path: { node: CallNode }) {
      const callee = path.node.callee;
      if (!callee) {
        return;
      }
      const argument = path.node.arguments?.[1];
      const argumentName =
        argument?.type === "Identifier"
          ? (argument.name ?? "missing")
          : (argument?.type ?? "missing");
      if (callee.type === "Identifier" && callee.name === "probe") {
        calls.local.push(argumentName);
        const target = path.node.arguments?.[0];
        calls.localTargets.push(
          target?.type === "Identifier" ? (target.name ?? "missing") : "missing",
        );
      } else if (
        callee.type === "MemberExpression" &&
        !callee.computed &&
        callee.property?.name === "probe"
      ) {
        calls.api.push(argumentName);
      }
    },
  });
  return calls;
}

const READY_CAPABILITIES = {
  models: [
    { value: "m1", name: "M1" },
    { value: "m2", name: "M2" },
  ],
  currentModelId: null,
  modes: [{ id: "default", name: "Default" }],
  currentModeId: null,
  configOptions: [],
  loadSession: false,
  nativeSystemPrompt: false,
  authMethods: [],
};

describe("resolveAcpAvailability", () => {
  it("探测成功显示模型与模式数量", () => {
    expect(
      resolveAcpAvailability({
        capabilities: READY_CAPABILITIES,
        probeError: null,
      }),
    ).toEqual({
      tone: "ready",
      label: "已探测 · 2 模型 1 模式",
    });
  });

  it("最近一次失败优先于旧的成功快照（卸载 Node 场景）", () => {
    expect(
      resolveAcpAvailability({
        capabilities: READY_CAPABILITIES,
        probeError: "未检测到 Node.js：该命令需要 Node.js 运行时",
      }),
    ).toEqual({ tone: "error", label: "不可用" });
  });

  it("失败显示不可用，未探测显示未检测", () => {
    expect(
      resolveAcpAvailability({
        capabilities: null,
        probeError: "找不到命令「npx」：请确认已安装并加入 PATH",
      }),
    ).toEqual({ tone: "error", label: "不可用" });
    expect(
      resolveAcpAvailability({ capabilities: null, probeError: null }),
    ).toEqual({ tone: "pending", label: "未检测" });
  });
});

describe("shouldAutoProbe", () => {
  it("成功或失败过的条目不再自动探测", () => {
    expect(shouldAutoProbe({ capabilities: null, probeError: null })).toBe(
      true,
    );
    expect(
      shouldAutoProbe({
        capabilities: null,
        probeError: "未检测到 Node.js",
      }),
    ).toBe(false);
    expect(
      shouldAutoProbe({
        capabilities: READY_CAPABILITIES,
        probeError: null,
      }),
    ).toBe(false);
  });
});

describe("nextAutoProbeTarget", () => {
  const items = [
    { id: 1, capabilities: null, probeError: null },
    { id: 2, capabilities: null, probeError: "失败" },
    { id: 3, capabilities: null, probeError: null },
    { id: 4, capabilities: READY_CAPABILITIES, probeError: null },
  ] as const;

  it("按列表顺序取第一个从未探测的条目", () => {
    expect(nextAutoProbeTarget(items, new Set())?.id).toBe(1);
    expect(nextAutoProbeTarget(items, new Set([1]))?.id).toBe(3);
  });

  it("已探测过（成功或失败）与已排队的条目不再入选", () => {
    expect(nextAutoProbeTarget(items, new Set([1, 3]))).toBeNull();
  });
});

describe("PROBE_TIMEOUT_SECS", () => {
  it("所有探测入口统一使用 120 秒上限，不按条目三态分叉", () => {
    // 修复前失败/已成功条目回落到服务端 15 秒默认值，Kimi 冷启动必然超时。
    expect(PROBE_TIMEOUT_SECS).toBe(120);
  });
});

describe("探测超时调用点", () => {
  it("组件六处探测（自动/保存后/废弃包迁移/详情重测/认证引导重测/手动）与智能体表单重探都传 PROBE_TIMEOUT_SECS", () => {
    const registry = probeCallArguments(
      fileURLToPath(new URL("./AcpHarnessRegistry.tsx", import.meta.url)),
    );
    expect(registry.local).toEqual([
      "PROBE_TIMEOUT_SECS",
      "PROBE_TIMEOUT_SECS",
      "PROBE_TIMEOUT_SECS",
      "PROBE_TIMEOUT_SECS",
      "PROBE_TIMEOUT_SECS",
      "PROBE_TIMEOUT_SECS",
    ]);
    // 调用点身份也要锁住：保存后与迁移后必须 probe(saved)，详情必须 probe(capabilityItem)，
    // 认证引导与手动检测都针对列表条目。
    expect(registry.localTargets).toEqual([
      "saved",
      "target",
      "saved",
      "capabilityItem",
      "item",
      "item",
    ]);
    // 组件内唯一 API 探测透传调用方传入的超时参数。
    expect(registry.api).toEqual(["timeoutSecs"]);

    const agents = probeCallArguments(
      fileURLToPath(new URL("../hooks/useAgentForm.ts", import.meta.url)),
    );
    expect(agents.local).toEqual([]);
    expect(agents.api).toEqual(["PROBE_TIMEOUT_SECS"]);
  });
});

describe("acpUsableFromItems", () => {
  it("最近一次失败优先：旧成功快照加新失败不算可用", () => {
    expect(
      acpUsableFromItems([
        { capabilities: READY_CAPABILITIES, probeError: "未检测到 Node.js" },
      ]),
    ).toBe(false);
    expect(
      acpUsableFromItems([{ capabilities: READY_CAPABILITIES, probeError: null }]),
    ).toBe(true);
    expect(acpUsableFromItems([])).toBe(false);
  });
});

describe("formatRelativeTime", () => {
  const now = 1_700_000_000_000;
  const minute = 60_000;
  const hour = 3_600_000;

  it("一分钟内显示刚刚，一小时内显示分钟，一天内显示小时", () => {
    expect(formatRelativeTime(now - 30_000, now)).toBe("刚刚");
    expect(formatRelativeTime(now - 5 * minute, now)).toBe("5 分钟前");
    expect(formatRelativeTime(now - 3 * hour, now)).toBe("3 小时前");
  });

  it("超过一天回退为绝对时间", () => {
    const text = formatRelativeTime(now - 2 * 86_400_000, now);
    expect(text).not.toBe("刚刚");
    expect(text).not.toContain("前");
  });
});

describe("shouldShowOnboarding", () => {
  it("数据未就绪、任一接入可用时不显示引导", () => {
    expect(
      shouldShowOnboarding({ settled: false, internalUsable: false, acpUsable: false }),
    ).toBe(false);
    expect(
      shouldShowOnboarding({ settled: true, internalUsable: true, acpUsable: false }),
    ).toBe(false);
    expect(
      shouldShowOnboarding({ settled: true, internalUsable: false, acpUsable: true }),
    ).toBe(false);
  });

  it("两份数据就绪且全部不可用时显示引导", () => {
    expect(
      shouldShowOnboarding({ settled: true, internalUsable: false, acpUsable: false }),
    ).toBe(true);
  });
});
