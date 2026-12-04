import { describe, expect, it } from "vitest";
import type { CustomHarness } from "@moon/shared";
import {
  DEPRECATED_PACKAGES,
  PRESET_NOTICES,
  buildUpdatedArgs,
  compareVersions,
  indexRegistryByPackage,
  parseNpxPackage,
  parsePackageToken,
  presetNotice,
  registryPresetValues,
  resolveBinaryCommand,
  resolveEntryUpdateState,
  type AcpRegistryAgent,
  type AcpRegistryPayload,
} from "./acpRegistryCatalog";

function agent(overrides: Partial<AcpRegistryAgent>): AcpRegistryAgent {
  return {
    id: "demo",
    name: "Demo",
    version: "1.0.0",
    summary: "",
    npx: null,
    platformBinary: null,
    windowsBinary: null,
    ...overrides,
  };
}

function payload(agents: AcpRegistryAgent[]): AcpRegistryPayload {
  return { agents, source: "network", fetchedAt: 1 };
}

describe("acpRegistryCatalog", () => {
  it("解析 npm 包 token：scoped、锁定与未锁版本", () => {
    expect(parsePackageToken("@a/b@1.2.3")).toEqual({
      package: "@a/b",
      pinnedVersion: "1.2.3",
    });
    expect(parsePackageToken("@a/b")).toEqual({
      package: "@a/b",
      pinnedVersion: null,
    });
    expect(parsePackageToken("pkg@2.6.0")).toEqual({
      package: "pkg",
      pinnedVersion: "2.6.0",
    });
    expect(parsePackageToken("pkg")).toEqual({
      package: "pkg",
      pinnedVersion: null,
    });
    expect(parsePackageToken("--stdio")).toBeNull();
    expect(parsePackageToken("@=bad")).toBeNull();
  });

  it("npx 类命令解析包并跳过旗标；非 npx 命令返回 null", () => {
    expect(parseNpxPackage("npx.cmd", ["-y", "@a/b@1.0.0", "--acp"])).toEqual({
      package: "@a/b",
      pinnedVersion: "1.0.0",
    });
    expect(parseNpxPackage("npx", ["--yes", "demo-cli", "acp"])).toEqual({
      package: "demo-cli",
      pinnedVersion: null,
    });
    expect(parseNpxPackage("npx.cmd", ["-y"])).toBeNull();
    expect(parseNpxPackage("node", ["agent.mjs"])).toBeNull();
  });

  it("版本比较：数值段比较、缺段补 0、非数字段返回 null", () => {
    expect(compareVersions("0.103.0", "0.104.0")).toBe(-1);
    expect(compareVersions("2.6.0", "0.99.9")).toBe(1);
    expect(compareVersions("1.0", "1.0.0")).toBe(0);
    expect(compareVersions("1.0.0-beta", "1.0.0")).toBeNull();
  });

  it("参数改写只替换包 token，其余原样保留", () => {
    expect(buildUpdatedArgs(["-y", "@a/b@1.0.0", "--acp"], "@a/b@2.0.0")).toEqual([
      "-y",
      "@a/b@2.0.0",
      "--acp",
    ]);
    expect(buildUpdatedArgs(["--acp"], "@a/b@2.0.0")).toBeNull();
  });

  it("二进制命令解析为 PATH 裸名", () => {
    expect(resolveBinaryCommand({ cmd: "./opencode.exe", args: [] })).toBe(
      "opencode",
    );
    expect(
      resolveBinaryCommand({ cmd: "dist-package\\cursor-agent.cmd", args: [] }),
    ).toBe("cursor-agent");
    expect(resolveBinaryCommand({ cmd: "./goose", args: [] })).toBe("goose");
  });

  it("registry 预设：npx 条目预填锁版本命令，二进制条目预填裸名", () => {
    const npxAgent = agent({
      id: "claude-acp",
      name: "Claude Code",
      version: "0.103.0",
      npx: { package: "@agentclientprotocol/claude-agent-acp@0.103.0", args: [] },
    });
    expect(registryPresetValues(npxAgent, "Windows NT 10.0")).toEqual({
      name: "Claude Code",
      command: "npx.cmd",
      argsText: "-y\n@agentclientprotocol/claude-agent-acp@0.103.0",
      notice: null,
    });
    expect(registryPresetValues(npxAgent, "Macintosh").command).toBe("npx");

    const binaryAgent = agent({
      id: "opencode",
      name: "OpenCode",
      version: "2.2.6",
      windowsBinary: { cmd: "./opencode.exe", args: ["acp"] },
    });
    expect(registryPresetValues(binaryAgent, "Windows NT 10.0")).toEqual({
      name: "OpenCode",
      command: "opencode",
      argsText: "acp",
      notice: null,
    });
  });

  it("registry 预设：非 Windows 不预填仅 Windows 二进制条目", () => {
    const binaryAgent = agent({
      id: "opencode",
      name: "OpenCode",
      version: "2.2.6",
      windowsBinary: { cmd: "./opencode.exe", args: ["acp"] },
    });

    const mac = registryPresetValues(
      binaryAgent,
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
    );
    expect(mac).toEqual({
      name: "OpenCode",
      command: "",
      argsText: "",
      notice: "「OpenCode」暂未提供本平台预设，请填写本机命令或改用 npx 条目。",
    });

    const linux = registryPresetValues(
      binaryAgent,
      "Mozilla/5.0 (X11; Linux x86_64)",
    );
    expect(linux.command).toBe("");
    expect(linux.notice).toContain("暂未提供本平台预设");
  });

  it("registry 预设：当前平台二进制优先于 Windows 二进制", () => {
    const agentWithBoth = agent({
      id: "opencode",
      name: "OpenCode",
      version: "2.2.6",
      platformBinary: { cmd: "./opencode-mac", args: ["acp"] },
      windowsBinary: { cmd: "./opencode.exe", args: ["acp"] },
    });

    expect(registryPresetValues(agentWithBoth, "Macintosh")).toEqual({
      name: "OpenCode",
      command: "opencode-mac",
      argsText: "acp",
      notice: null,
    });
    // Windows 后端只返回 windows-x86_64 作为 platformBinary；旧字段仍兼容。
    expect(
      registryPresetValues(
        agent({
          id: "win-only",
          name: "WinOnly",
          windowsBinary: { cmd: "./win.exe", args: [] },
        }),
        "Windows NT 10.0",
      ).command,
    ).toBe("win");
  });

  it("条目版本状态：可更新 / 已是最新 / 未锁版本 / 未知包 / 非 npx", () => {
    const registry = indexRegistryByPackage(
      payload([
        agent({
          id: "claude-acp",
          version: "0.103.0",
          npx: { package: "@agentclientprotocol/claude-agent-acp@0.103.0", args: [] },
        }),
      ]),
    );

    const outdated: Pick<CustomHarness, "command" | "args"> = {
      command: "npx.cmd",
      args: ["-y", "@agentclientprotocol/claude-agent-acp@0.102.0"],
    };
    expect(resolveEntryUpdateState(outdated, registry)).toEqual({
      kind: "update-available",
      currentVersion: "0.102.0",
      latestVersion: "0.103.0",
      updatedArgs: ["-y", "@agentclientprotocol/claude-agent-acp@0.103.0"],
    });

    const current: Pick<CustomHarness, "command" | "args"> = {
      command: "npx.cmd",
      args: ["-y", "@agentclientprotocol/claude-agent-acp@0.103.0"],
    };
    expect(resolveEntryUpdateState(current, registry)).toEqual({
      kind: "up-to-date",
      version: "0.103.0",
    });

    const unpinned: Pick<CustomHarness, "command" | "args"> = {
      command: "npx.cmd",
      args: ["-y", "@agentclientprotocol/claude-agent-acp"],
    };
    expect(resolveEntryUpdateState(unpinned, registry)).toEqual({
      kind: "unpinned",
      latestVersion: "0.103.0",
    });

    const unknown: Pick<CustomHarness, "command" | "args"> = {
      command: "npx.cmd",
      args: ["-y", "@acme/unknown@1.0.0"],
    };
    expect(resolveEntryUpdateState(unknown, registry).kind).toBe(
      "unknown-package",
    );

    const notNpx: Pick<CustomHarness, "command" | "args"> = {
      command: "opencode",
      args: ["acp"],
    };
    expect(resolveEntryUpdateState(notNpx, registry).kind).toBe("not-npx");

    const emptyRegistry = indexRegistryByPackage(null);
    expect(resolveEntryUpdateState(current, emptyRegistry).kind).toBe(
      "no-registry",
    );
  });

  it("按包名建索引并跳过无 npx 分发的条目", () => {
    const index = indexRegistryByPackage(
      payload([
        agent({ id: "a", npx: { package: "a@1.0.0", args: [] } }),
        agent({ id: "binary-only", windowsBinary: { cmd: "./x.exe", args: [] } }),
      ]),
    );
    expect(index.has("a")).toBe(true);
    expect(index.has("binary-only")).toBe(false);
  });
  it("废弃包：映射到新官方包并锁注册表版本", () => {
    expect(DEPRECATED_PACKAGES["@zed-industries/codex-acp"]?.replacement).toBe(
      "@agentclientprotocol/codex-acp",
    );

    const registry = indexRegistryByPackage(
      payload([
        agent({
          id: "codex-acp",
          version: "2.6.0",
          npx: { package: "@agentclientprotocol/codex-acp@2.6.0", args: [] },
        }),
      ]),
    );
    const state = resolveEntryUpdateState(
      {
        command: "npx.cmd",
        args: ["-y", "@zed-industries/codex-acp", "--acp"],
      },
      registry,
    );
    expect(state).toEqual({
      kind: "deprecated",
      currentPackage: "@zed-industries/codex-acp",
      replacementPackage: "@agentclientprotocol/codex-acp",
      latestVersion: "2.6.0",
      updatedArgs: ["-y", "@agentclientprotocol/codex-acp@2.6.0", "--acp"],
    });
  });

  it("废弃包：注册表不可用时迁移到不带版本的新包", () => {
    const state = resolveEntryUpdateState(
      {
        command: "npx.cmd",
        args: ["-y", "@zed-industries/claude-code-acp"],
      },
      new Map(),
    );
    expect(state).toEqual({
      kind: "deprecated",
      currentPackage: "@zed-industries/claude-code-acp",
      replacementPackage: "@agentclientprotocol/claude-agent-acp",
      latestVersion: null,
      updatedArgs: ["-y", "@agentclientprotocol/claude-agent-acp"],
    });
  });

  it("废弃映射不误伤未知包与同 scope 其他包", () => {
    const registry = indexRegistryByPackage(
      payload([agent({ id: "a", npx: { package: "a@1.0.0", args: [] } })]),
    );
    expect(
      resolveEntryUpdateState(
        { command: "npx.cmd", args: ["-y", "@acme/unknown@1.0.0"] },
        registry,
      ),
    ).toEqual({ kind: "unknown-package" });
    expect(
      resolveEntryUpdateState(
        { command: "npx.cmd", args: ["-y", "@zed-industries/other@1.0.0"] },
        registry,
      ),
    ).toEqual({ kind: "unknown-package" });
  });

  it("预设提示按包名命中且未收录返回 undefined", () => {
    expect(PRESET_NOTICES["@qoder-ai/qodercli"]).toContain("登录");
    expect(PRESET_NOTICES["@google/gemini-cli"]).toContain("Antigravity");
    expect(PRESET_NOTICES["@acme/unknown"]).toBeUndefined();
  });
  it("预设提示按包名匹配 agent，非 npx 返回 null", () => {
    const qoder = agent({
      id: "qoder",
      npx: { package: "@qoder-ai/qodercli@1.1.96", args: ["--acp"] },
    });
    expect(presetNotice(qoder)).toContain("登录");
    const binary = agent({
      id: "opencode",
      windowsBinary: { cmd: "./opencode.exe", args: ["acp"] },
    });
    expect(presetNotice(binary)).toBeNull();
    expect(presetNotice(agent({ npx: { package: "unknown@1.0.0", args: [] } }))).toBeNull();
  });
});

