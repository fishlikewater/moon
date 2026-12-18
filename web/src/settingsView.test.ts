import { describe, expect, it } from "vitest";
import {
  binarySourceLabel,
  binaryStatus,
  parseSettingsDraft,
  settingsToDraft,
  SETTINGS_LIMITS,
  type SettingsDraft,
} from "./settingsView";

const VALID: SettingsDraft = {
  defaultRoomPermissionMode: "plan",
  defaultRoomDiscussionRounds: "8",
  contextCompressionEnabled: false,
  contextBudgetChars: "8000",
  attachmentMaxFileBytes: "26214400",
  attachmentMaxFilesPerMessage: "4",
  runTimeoutSecs: "1800",
  zcodeBinPath: "",
  codexBinPath: "",
  remoteAccessEnabled: false,
  remoteAccessPort: "8443",
  suggestNextPromptEnabled: false,
  suggestNextPromptProviderId: "0",
  suggestNextPromptModelId: "",
  notifyRunFinished: true,
  notifyRunFailed: true,
  notifyNeedsYou: true,
  notifyDesktopEnabled: true,
  autoResumeTasks: true,
};

describe("parseSettingsDraft", () => {
  it("解析合法草稿并保留所有字段", () => {
    const result = parseSettingsDraft(VALID);
    expect(result.ok).toBe(true);
    if (!result.ok) {
      return;
    }
    expect(result.settings).toEqual({
      defaultRoomPermissionMode: "plan",
      defaultRoomDiscussionRounds: 8,
      contextCompressionEnabled: false,
      contextBudgetChars: 8000,
      attachmentMaxFileBytes: 26_214_400,
      attachmentMaxFilesPerMessage: 4,
      runTimeoutSecs: 1800,
      zcodeBinPath: "",
      codexBinPath: "",
      remoteAccessEnabled: false,
      remoteAccessPort: 8_443,
      suggestNextPromptEnabled: false,
      suggestNextPromptProviderId: 0,
      suggestNextPromptModelId: "",
      notifyRunFinished: true,
      notifyRunFailed: true,
      notifyNeedsYou: true,
      notifyDesktopEnabled: true,
      autoResumeTasks: true,
    });
  });

  it("覆盖路径去掉首尾空白并允许为空", () => {
    const filled = parseSettingsDraft({
      ...VALID,
      zcodeBinPath: String.raw`  D:\Tools\zcode.cjs  `,
      codexBinPath: "   ",
    });
    expect(filled.ok).toBe(true);
    if (filled.ok) {
      expect(filled.settings.zcodeBinPath).toBe(String.raw`D:\Tools\zcode.cjs`);
      expect(filled.settings.codexBinPath).toBe("");
    }
  });

  it("覆盖路径超过上限时报错", () => {
    const tooLong = "x".repeat(SETTINGS_LIMITS.harnessBinPathChars + 1);
    const result = parseSettingsDraft({ ...VALID, zcodeBinPath: tooLong });
    expect(result.ok).toBe(false);
    if (!result.ok) {
      expect(result.errors.zcodeBinPath).toBe(
        "zcode 路径不能超过 1024 个字符",
      );
    }
  });

  it("上下文预算上限为一百万", () => {
    const max = parseSettingsDraft({
      ...VALID,
      contextBudgetChars: String(SETTINGS_LIMITS.contextBudgetChars.max),
    });
    expect(max.ok).toBe(true);
    if (max.ok) {
      expect(max.settings.contextBudgetChars).toBe(1_000_000);
    }
    const over = parseSettingsDraft({
      ...VALID,
      contextBudgetChars: "1000001",
    });
    expect(over.ok).toBe(false);
  });

  it("上下文预算与单个附件接受 K/M 单位并换算为整数", () => {
    const result = parseSettingsDraft({
      ...VALID,
      contextBudgetChars: "64K",
      attachmentMaxFileBytes: "25M",
    });
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.settings.contextBudgetChars).toBe(64_000);
      expect(result.settings.attachmentMaxFileBytes).toBe(26_214_400);
    }
    const boundaries = parseSettingsDraft({
      ...VALID,
      contextBudgetChars: "1m",
      attachmentMaxFileBytes: "100M",
    });
    expect(boundaries.ok).toBe(true);
    if (boundaries.ok) {
      expect(boundaries.settings.contextBudgetChars).toBe(1_000_000);
      expect(boundaries.settings.attachmentMaxFileBytes).toBe(104_857_600);
    }
  });

  it("K/M 换算后越界、非整数或格式错误时拒绝", () => {
    for (const [key, value] of [
      ["contextBudgetChars", "1.9K"],
      ["contextBudgetChars", "1.5M"],
      ["contextBudgetChars", "64KB"],
      ["contextBudgetChars", "-1K"],
      ["attachmentMaxFileBytes", "1K"],
      ["attachmentMaxFileBytes", "101M"],
      ["attachmentMaxFileBytes", "1.2M"],
      ["attachmentMaxFileBytes", "25MB"],
    ] as const) {
      const result = parseSettingsDraft({ ...VALID, [key]: value });
      expect(result.ok).toBe(false);
      if (!result.ok) {
        expect(result.errors[key]).toBeTypeOf("string");
      }
    }
  });

  it("草稿回显用无损 K/M 写法且往返不丢值", () => {
    const draft = settingsToDraft({
      defaultRoomPermissionMode: "auto",
      defaultRoomDiscussionRounds: 5,
      contextCompressionEnabled: true,
      contextBudgetChars: 24_000,
      attachmentMaxFileBytes: 26_214_400,
      attachmentMaxFilesPerMessage: 10,
      runTimeoutSecs: 1_800,
      zcodeBinPath: "",
      codexBinPath: "",
      remoteAccessEnabled: false,
      remoteAccessPort: 8_443,
      suggestNextPromptEnabled: false,
      suggestNextPromptProviderId: 0,
      suggestNextPromptModelId: "",
      notifyRunFinished: true,
      notifyRunFailed: true,
      notifyNeedsYou: true,
      notifyDesktopEnabled: true,
      autoResumeTasks: true,
    });
    expect(draft.contextBudgetChars).toBe("24K");
    expect(draft.attachmentMaxFileBytes).toBe("25M");
    const parsed = parseSettingsDraft(draft);
    expect(parsed.ok && parsed.settings.contextBudgetChars).toBe(24_000);
    expect(parsed.ok && parsed.settings.attachmentMaxFileBytes).toBe(26_214_400);
  });

  it("运行时长接受 0 与合法区间，拒绝越界", () => {
    for (const value of ["0", "60", "86400"]) {
      const result = parseSettingsDraft({ ...VALID, runTimeoutSecs: value });
      expect(result.ok).toBe(true);
      if (result.ok) {
        expect(result.settings.runTimeoutSecs).toBe(Number(value));
      }
    }
    for (const value of ["59", "86401", "abc", "-1"]) {
      const result = parseSettingsDraft({ ...VALID, runTimeoutSecs: value });
      expect(result.ok).toBe(false);
      if (!result.ok) {
        expect(result.errors.runTimeoutSecs).toMatch(/运行总时长上限/);
      }
    }
  });

  it("拒绝越界与非法数字", () => {
    for (const [key, value, errorKey] of [
      ["defaultRoomDiscussionRounds", "0", "defaultRoomDiscussionRounds"],
      ["defaultRoomDiscussionRounds", "51", "defaultRoomDiscussionRounds"],
      ["contextBudgetChars", "1999", "contextBudgetChars"],
      ["contextBudgetChars", "1000001", "contextBudgetChars"],
      ["attachmentMaxFileBytes", "1024", "attachmentMaxFileBytes"],
      ["attachmentMaxFilesPerMessage", "21", "attachmentMaxFilesPerMessage"],
      ["attachmentMaxFilesPerMessage", "abc", "attachmentMaxFilesPerMessage"],
      ["remoteAccessPort", "1023", "remoteAccessPort"],
      ["remoteAccessPort", "65536", "remoteAccessPort"],
    ] as const) {
      const result = parseSettingsDraft({ ...VALID, [key]: value });
      expect(result.ok).toBe(false);
      if (!result.ok) {
        expect(result.errors[errorKey]).toBeTypeOf("string");
        expect(Object.keys(result.errors)).toEqual([errorKey]);
      }
    }
  });

  it("接受边界值", () => {
    const result = parseSettingsDraft({
      ...VALID,
      defaultRoomDiscussionRounds: String(SETTINGS_LIMITS.discussionRounds.min),
      contextBudgetChars: String(SETTINGS_LIMITS.contextBudgetChars.max),
      attachmentMaxFileBytes: String(
        SETTINGS_LIMITS.attachmentMaxFileBytes.min,
      ),
      attachmentMaxFilesPerMessage: String(
        SETTINGS_LIMITS.attachmentMaxFilesPerMessage.max,
      ),
      runTimeoutSecs: String(SETTINGS_LIMITS.runTimeoutSecs.max),
    });
    expect(result.ok).toBe(true);
  });

  it("服务端设置往返为草稿再解析后不丢值", () => {
    const result = parseSettingsDraft(
      settingsToDraft({
        defaultRoomPermissionMode: "full",
        defaultRoomDiscussionRounds: 9,
        contextCompressionEnabled: true,
        contextBudgetChars: 12_345,
        attachmentMaxFileBytes: 2_000_000,
        attachmentMaxFilesPerMessage: 3,
        runTimeoutSecs: 0,
        zcodeBinPath: "",
        codexBinPath: "",
        remoteAccessEnabled: true,
        remoteAccessPort: 9_443,
        suggestNextPromptEnabled: true,
        suggestNextPromptProviderId: 5,
        suggestNextPromptModelId: "deepseek-v4.1-flash",
        notifyRunFinished: true,
        notifyRunFailed: false,
        notifyNeedsYou: true,
        notifyDesktopEnabled: false,
        autoResumeTasks: false,
      }),
    );
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.settings.defaultRoomPermissionMode).toBe("full");
      expect(result.settings.contextBudgetChars).toBe(12_345);
      expect(result.settings.runTimeoutSecs).toBe(0);
      expect(result.settings.remoteAccessEnabled).toBe(true);
      expect(result.settings.remoteAccessPort).toBe(9_443);
      expect(result.settings.suggestNextPromptEnabled).toBe(true);
      expect(result.settings.suggestNextPromptProviderId).toBe(5);
      expect(result.settings.suggestNextPromptModelId).toBe(
        "deepseek-v4.1-flash",
      );
    }
  });

  it("建议下一提示开启时必须选择供应商与模型", () => {
    const missingProvider = parseSettingsDraft({
      ...VALID,
      suggestNextPromptEnabled: true,
      suggestNextPromptModelId: "m1",
    });
    expect(missingProvider.ok).toBe(false);
    if (!missingProvider.ok) {
      expect(missingProvider.errors.suggestNextPromptProviderId).toBe(
        "开启建议下一提示时必须选择供应商",
      );
    }
    const missingModel = parseSettingsDraft({
      ...VALID,
      suggestNextPromptEnabled: true,
      suggestNextPromptProviderId: "3",
    });
    expect(missingModel.ok).toBe(false);
    if (!missingModel.ok) {
      expect(missingModel.errors.suggestNextPromptModelId).toBe(
        "开启建议下一提示时必须选择模型",
      );
    }
    const valid = parseSettingsDraft({
      ...VALID,
      suggestNextPromptEnabled: true,
      suggestNextPromptProviderId: "3",
      suggestNextPromptModelId: "  m1  ",
    });
    expect(valid.ok).toBe(true);
    if (valid.ok) {
      expect(valid.settings.suggestNextPromptProviderId).toBe(3);
      expect(valid.settings.suggestNextPromptModelId).toBe("m1");
    }
  });

  it("建议下一提示关闭时允许空选", () => {
    const result = parseSettingsDraft({
      ...VALID,
      suggestNextPromptEnabled: false,
      suggestNextPromptProviderId: "0",
      suggestNextPromptModelId: "",
    });
    expect(result.ok).toBe(true);
  });

  it("建议模型 id 超过长度上限时拒绝", () => {
    const result = parseSettingsDraft({
      ...VALID,
      suggestNextPromptEnabled: true,
      suggestNextPromptProviderId: "3",
      suggestNextPromptModelId: "x".repeat(
        SETTINGS_LIMITS.suggestionModelIdChars + 1,
      ),
    });
    expect(result.ok).toBe(false);
    if (!result.ok) {
      expect(result.errors.suggestNextPromptModelId).toBe(
        `建议模型不能超过 ${SETTINGS_LIMITS.suggestionModelIdChars} 个字符`,
      );
    }
  });

  it("远程访问端口取边界值并保留开关", () => {
    const result = parseSettingsDraft({
      ...VALID,
      remoteAccessEnabled: true,
      remoteAccessPort: String(SETTINGS_LIMITS.remoteAccessPort.min),
    });
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.settings.remoteAccessEnabled).toBe(true);
      expect(result.settings.remoteAccessPort).toBe(
        SETTINGS_LIMITS.remoteAccessPort.min,
      );
    }
  });
});

describe("binarySourceLabel", () => {
  it("映射已知来源并原样返回未知来源", () => {
    expect(binarySourceLabel("configured")).toBe("手动指定");
    expect(binarySourceLabel("protocol")).toBe("URL 协议处理器");
    expect(binarySourceLabel("vendor_default")).toBe("默认安装位置");
    expect(binarySourceLabel("fallback")).toBe("自动检测失败");
    expect(binarySourceLabel("something-new")).toBe("something-new");
  });
});

describe("binaryStatus", () => {
  it("区分可用、未检测到与路径不存在", () => {
    expect(
      binaryStatus({
        path: String.raw`D:\ZCode\resources\glm\zcode.cjs`,
        source: "protocol",
        exists: true,
        searched: [],
      }),
    ).toEqual({ label: "可用", tone: "ok" });
    expect(
      binaryStatus({ path: "", source: "fallback", exists: false, searched: [] }),
    ).toEqual({ label: "未检测到", tone: "warn" });
    expect(
      binaryStatus({
        path: String.raw`D:\missing\codex.exe`,
        source: "configured",
        exists: false,
        searched: [],
      }),
    ).toEqual({ label: "路径不存在", tone: "warn" });
  });
});
