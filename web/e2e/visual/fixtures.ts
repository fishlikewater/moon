import type {
  AcpRegistryPayload,
} from "../../src/acpRegistryCatalog";
import type {
  Agent,
  ApiProvider,
  AppSettings,
  ContextPreview,
  HarnessBinariesResponse,
  HarnessCapabilityList,
  HarnessModelCatalog,
  InboxResponse,
  Message,
  ModelPrice,
  QueueSnapshot,
  RemoteDevice,
  RemoteServerStatus,
  Room,
  RoomFiles,
  Task,
  UsageSummary,
} from "@moon/shared";
import { FIXED_NOW } from "./matrix";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;
const NOW = FIXED_NOW;

const agents: Agent[] = [
  {
    id: 1,
    name: "视觉主持人",
    persona: "负责拆解目标、分派成员并汇总结论。",
    harness: "zcode",
    modelConfig: { model: "glm-5", reasoningLevel: "high" },
    builtinRole: "moderator",
    customHarnessId: null,
    workspaceDir: null,
    createdAt: NOW - 9 * DAY,
  },
  {
    id: 2,
    name: "视觉助手",
    persona: "负责前端实现、设计系统与截图基线维护。",
    harness: "zcode",
    modelConfig: { model: "glm-5", reasoningLevel: "high" },
    builtinRole: null,
    customHarnessId: null,
    workspaceDir: null,
    createdAt: NOW - 8 * DAY,
  },
  {
    id: 3,
    name: "审查员",
    persona: "独立检查验收标准、回归风险与规范一致性。",
    harness: "codex",
    modelConfig: { model: "gpt-5-codex" },
    builtinRole: null,
    customHarnessId: null,
    workspaceDir: null,
    createdAt: NOW - 7 * DAY,
  },
];

const groupRoom: Room = {
  id: 1,
  name: "视觉房间",
  roomType: "group",
  workspaceDir: "E:/Projects/moon",
  workspaceDirs: ["E:/Projects/moon"],
  moderatorAgentId: 1,
  memberIds: [1, 2, 3],
  noMentionMode: "moderator",
  discussionMaxRounds: 5,
  permissionMode: "auto",
  createdAt: NOW - 6 * DAY,
  lastActivityAt: NOW - 10 * MINUTE,
};

const directRoom: Room = {
  id: 20,
  name: "与 视觉助手 对话",
  roomType: "direct",
  workspaceDir: "C:/Users/visual/.moon/harness-sessions/direct-workspaces/direct-2",
  workspaceDirs: [
    "C:/Users/visual/.moon/harness-sessions/direct-workspaces/direct-2",
  ],
  moderatorAgentId: null,
  memberIds: [2],
  noMentionMode: "mentioned",
  discussionMaxRounds: 1,
  permissionMode: "auto",
  createdAt: NOW - 5 * DAY,
  lastActivityAt: NOW - 7 * MINUTE,
};

function message(
  id: number,
  roomId: number,
  seq: number,
  senderType: Message["senderType"],
  content: string,
  createdAt: number,
  senderAgentId: number | null = null,
): Message {
  return {
    id,
    roomId,
    seq,
    senderType,
    senderAgentId,
    status: "final",
    kind: "reply",
    runId: null,
    content,
    taskId: null,
    createdAt,
  };
}

const groupMessages: Message[] = [
  message(101, 1, 1, "user", "先把设计系统控件和 token 棘轮收尾，再补截图基线。", NOW - 40 * MINUTE),
  message(102, 1, 2, "agent", "控件与裸值棘轮已完成，接下来生成 6 个界面的亮/暗宽窄基线。", NOW - 38 * MINUTE, 2),
  message(103, 1, 3, "user", "先把截图基线补齐，页面视觉不要改。", NOW - 12 * MINUTE),
  message(104, 1, 4, "agent", "收到：截图只记录当前视觉，发现偏差另立任务。", NOW - 10 * MINUTE, 1),
  {
    ...message(105, 1, 5, "agent", "已生成 24 张基线草稿，等待逐张走查。", NOW - 9 * MINUTE, 2),
    kind: "progress",
  },
];

const directMessages: Message[] = [
  message(201, 20, 1, "user", "帮我看下直聊的输入区状态。", NOW - 30 * MINUTE),
  message(202, 20, 2, "agent", "输入区在运行中会切换为停止按钮，取消后恢复发送。", NOW - 29 * MINUTE, 2),
  message(203, 20, 3, "user", "把结论记到截图基线里。", NOW - 8 * MINUTE),
  message(204, 20, 4, "agent", "好，直聊宽屏与窄屏都会覆盖亮/暗两套主题。", NOW - 7 * MINUTE, 2),
];

const tasks: Task[] = [
  {
    id: 301,
    roomId: 1,
    title: "视觉任务：截图基线",
    description: "补齐 6 个关键界面的亮/暗宽窄截图基线。",
    status: "in_progress",
    priority: "high",
    assigneeAgentId: 2,
    dueAt: NOW + DAY,
    scheduledAt: null,
    plan: null,
    createdByAgentId: 1,
    createdAt: NOW - 4 * DAY,
    updatedAt: NOW - 1 * HOUR,
    worktreePath: null,
    worktreeBranch: null,
  },
  {
    id: 302,
    roomId: 1,
    title: "视觉任务：房间迁移",
    description: "房间页迁移到 features/chat 与 features/room。",
    status: "backlog",
    priority: "normal",
    assigneeAgentId: 3,
    dueAt: null,
    scheduledAt: null,
    plan: null,
    createdByAgentId: 1,
    createdAt: NOW - 3 * DAY,
    updatedAt: NOW - 2 * DAY,
    worktreePath: null,
    worktreeBranch: null,
  },
  {
    id: 303,
    roomId: 1,
    title: "视觉任务：用量页复核",
    description: "核对成本统计与按天分组的展示。",
    status: "review",
    priority: "normal",
    assigneeAgentId: 1,
    dueAt: NOW + 2 * DAY,
    scheduledAt: null,
    plan: null,
    createdByAgentId: 1,
    createdAt: NOW - 2 * DAY,
    updatedAt: NOW - 3 * HOUR,
    worktreePath: null,
    worktreeBranch: null,
  },
  {
    id: 304,
    roomId: 1,
    title: "视觉任务：设计系统规范",
    description: "同步 token、控件与视觉回归规范。",
    status: "done",
    priority: "low",
    assigneeAgentId: 2,
    dueAt: null,
    scheduledAt: null,
    plan: null,
    createdByAgentId: 1,
    createdAt: NOW - 6 * DAY,
    updatedAt: NOW - 1 * DAY,
    worktreePath: null,
    worktreeBranch: null,
  },
  {
    id: 305,
    roomId: 1,
    title: "视觉任务：窄屏检查",
    description: "确认 420px 下侧栏折叠与输入区不溢出。",
    status: "blocked",
    priority: "urgent",
    assigneeAgentId: 2,
    dueAt: NOW - HOUR,
    scheduledAt: null,
    plan: null,
    createdByAgentId: 1,
    createdAt: NOW - 5 * DAY,
    updatedAt: NOW - 30 * MINUTE,
    worktreePath: null,
    worktreeBranch: null,
  },
];

const settings: AppSettings = {
  defaultRoomPermissionMode: "auto",
  defaultRoomDiscussionRounds: 5,
  contextCompressionEnabled: true,
  contextBudgetChars: 24_000,
  attachmentMaxFileBytes: 26_214_400,
  attachmentMaxFilesPerMessage: 10,
  runTimeoutSecs: 1_800,
  zcodeBinPath: "",
  codexBinPath: "",
  remoteAccessEnabled: true,
  remoteAccessPort: 8_443,
  suggestNextPromptEnabled: false,
  suggestNextPromptProviderId: 0,
  suggestNextPromptModelId: "",
};

const provider: ApiProvider = {
  id: 7,
  name: "9router 本地中转",
  protocol: "openai",
  baseUrl: "http://127.0.0.1:20128/v1",
  apiKey: "sk-visual-fixture",
  enabled: true,
  models: [
    {
      id: "glm-5",
      name: "GLM-5",
      contextWindow: 200_000,
      reasoningLevels: ["low", "high"],
      inputTypes: ["text"],
    },
    {
      id: "gpt-5-codex",
      name: "GPT-5 Codex",
      contextWindow: 272_000,
      reasoningLevels: ["low", "medium", "high"],
      inputTypes: ["text", "image"],
    },
  ],
  agentCount: 2,
  createdAt: NOW - 10 * DAY,
  updatedAt: NOW - 1 * DAY,
};

const capabilities: HarnessCapabilityList = {
  builtin: [
    {
      kind: "zcode",
      capabilities: {
        resume: true,
        nativeSystemPrompt: true,
        interactiveApproval: true,
        permissionModes: true,
        modelSelection: true,
        reasoningLevels: true,
        additionalDirectories: true,
      },
    },
    {
      kind: "codex",
      capabilities: {
        resume: true,
        nativeSystemPrompt: true,
        interactiveApproval: true,
        permissionModes: true,
        modelSelection: true,
        reasoningLevels: true,
        additionalDirectories: true,
      },
    },
    {
      kind: "kimi-code",
      capabilities: {
        resume: true,
        nativeSystemPrompt: true,
        interactiveApproval: false,
        permissionModes: true,
        modelSelection: true,
        reasoningLevels: true,
        additionalDirectories: true,
      },
    },
  ],
  custom: [],
};

const zcodeModels: HarnessModelCatalog = {
  harness: "zcode",
  available: true,
  models: [
    {
      key: "7:glm-5",
      providerId: "7",
      providerName: "9router 本地中转",
      modelId: "glm-5",
      reasoningLevels: ["low", "high"],
      defaultReasoningLevel: "high",
    },
  ],
  message: null,
};

const codexModels: HarnessModelCatalog = {
  harness: "codex",
  available: true,
  models: [
    {
      key: "7:gpt-5-codex",
      providerId: "7",
      providerName: "9router 本地中转",
      modelId: "gpt-5-codex",
      reasoningLevels: ["low", "medium", "high"],
      defaultReasoningLevel: "high",
    },
  ],
  message: null,
};

const binaries: HarnessBinariesResponse = {
  zcode: {
    path: "C:/Users/visual/.zcode/zcode.cmd",
    source: "configured",
    exists: true,
    searched: [],
  },
  codex: {
    path: "",
    source: "fallback",
    exists: false,
    searched: ["C:/Users/visual/AppData/Local/Programs/codex/codex.exe"],
  },
};

const acpRegistry: AcpRegistryPayload = {
  agents: [],
  source: "snapshot",
  fetchedAt: NOW - HOUR,
};

const usage: UsageSummary = {
  from: NOW - 7 * DAY,
  to: NOW,
  totals: {
    runs: 12,
    runsWithUsage: 10,
    tokens: 1_284_600,
    costMicros: 2_475_000,
    unpricedRuns: 2,
  },
  byModel: [
    {
      key: "glm-5",
      label: "GLM-5",
      runs: 7,
      tokens: 812_000,
      costMicros: 1_600_000,
      unpricedRuns: 0,
    },
    {
      key: "gpt-5-codex",
      label: "GPT-5 Codex",
      runs: 5,
      tokens: 472_600,
      costMicros: 875_000,
      unpricedRuns: 2,
    },
  ],
  byAgent: [
    {
      key: "1",
      label: "视觉主持人",
      runs: 4,
      tokens: 410_000,
      costMicros: 820_000,
      unpricedRuns: 0,
    },
    {
      key: "2",
      label: "视觉助手",
      runs: 6,
      tokens: 704_600,
      costMicros: 1_255_000,
      unpricedRuns: 1,
    },
    {
      key: "3",
      label: "审查员",
      runs: 2,
      tokens: 170_000,
      costMicros: 400_000,
      unpricedRuns: 1,
    },
  ],
  byRoom: [
    {
      key: "1",
      label: "视觉房间",
      runs: 12,
      tokens: 1_284_600,
      costMicros: 2_475_000,
      unpricedRuns: 2,
    },
  ],
  byDay: [
    { day: "2026-11-25", runs: 1, tokens: 84_000, costMicros: 145_000 },
    { day: "2026-11-26", runs: 2, tokens: 196_000, costMicros: 360_000 },
    { day: "2026-11-27", runs: 1, tokens: 92_000, costMicros: 170_000 },
    { day: "2026-11-28", runs: 3, tokens: 328_600, costMicros: 640_000 },
    { day: "2026-11-29", runs: 2, tokens: 241_000, costMicros: 480_000 },
    { day: "2026-11-30", runs: 2, tokens: 214_000, costMicros: 420_000 },
    { day: "2026-12-01", runs: 1, tokens: 129_000, costMicros: 260_000 },
  ],
};

const prices: ModelPrice[] = [
  {
    modelId: "glm-5",
    pricePerMillionMicros: 1_970_000,
    updatedAt: NOW - 2 * DAY,
  },
  {
    modelId: "gpt-5-codex",
    pricePerMillionMicros: 1_850_000,
    updatedAt: NOW - 2 * DAY,
  },
];

const queue: QueueSnapshot = {
  roomId: 1,
  paused: false,
  jobs: [],
};

const files: RoomFiles = {
  roomId: 1,
  roots: [
    {
      id: "room-0",
      label: "房间工作区",
      kind: "room",
      agentId: null,
      path: "E:/Projects/moon",
      files: [
        { path: "README.md", size: 4_821, modifiedAt: NOW - 2 * DAY },
        { path: "ROADMAP.md", size: 28_640, modifiedAt: NOW - 1 * DAY },
        { path: "web/src/App.tsx", size: 17_204, modifiedAt: NOW - 3 * HOUR },
        {
          path: "web/src/pages/RoomPage.tsx",
          size: 111_208,
          modifiedAt: NOW - 5 * HOUR,
        },
      ],
      truncated: false,
    },
  ],
};

const contextPreview: ContextPreview = {
  enabled: true,
  budgetChars: 24_000,
  rawChars: 820,
  effectiveChars: 820,
  estimatedTokens: 205,
  includedMessages: 5,
  compressedMessages: 0,
  omittedMessages: 0,
  sessionReused: false,
};

const remoteServer: RemoteServerStatus = {
  running: true,
  port: 8_443,
  addresses: ["https://192.168.1.20:8443"],
  fingerprint: "AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99",
  notAfter: "2035-11-28",
  error: null,
};

const remoteDevices: RemoteDevice[] = [
  {
    id: 1,
    name: "视觉手机",
    scope: "read_only",
    createdAt: NOW - 3 * DAY,
    lastSeenAt: NOW - 2 * HOUR,
    revokedAt: null,
  },
  {
    id: 2,
    name: "视觉平板",
    scope: "operable",
    createdAt: NOW - 2 * DAY,
    lastSeenAt: NOW - 30 * MINUTE,
    revokedAt: null,
  },
];

const inbox: InboxResponse = {
  items: [
    {
      key: "interaction:101",
      roomId: 1,
      roomName: "视觉房间",
      agentId: 2,
      agentName: "视觉助手",
      reason: "approval",
      section: "needs_you",
      createdAt: NOW - 3 * MINUTE,
      unreadCount: 0,
      interactionId: 101,
      interactionStatus: "pending",
      runId: 21,
      snoozedUntil: null,
    },
    {
      key: "run:22:failed",
      roomId: 1,
      roomName: "视觉房间",
      agentId: 3,
      agentName: "审查员",
      reason: "failed",
      section: "needs_you",
      createdAt: NOW - 25 * MINUTE,
      unreadCount: 0,
      interactionId: null,
      interactionStatus: null,
      runId: 22,
      snoozedUntil: null,
    },
    {
      key: "room:20:unread",
      roomId: 20,
      roomName: "与 视觉助手 对话",
      agentId: 2,
      agentName: "视觉助手",
      reason: "unread",
      section: "needs_you",
      createdAt: NOW - 40 * MINUTE,
      unreadCount: 2,
      interactionId: null,
      interactionStatus: null,
      runId: null,
      snoozedUntil: null,
    },
    {
      key: "run:23:running",
      roomId: 1,
      roomName: "视觉房间",
      agentId: 2,
      agentName: "视觉助手",
      reason: "running",
      section: "running",
      createdAt: NOW - 2 * MINUTE,
      unreadCount: 0,
      interactionId: null,
      interactionStatus: null,
      runId: 23,
      snoozedUntil: null,
    },
    {
      key: "room:1:unread:snoozed",
      roomId: 1,
      roomName: "视觉房间",
      agentId: 3,
      agentName: "审查员",
      reason: "unread",
      section: "snoozed",
      createdAt: NOW - 3 * HOUR,
      unreadCount: 1,
      interactionId: null,
      interactionStatus: null,
      runId: null,
      snoozedUntil: NOW + HOUR,
    },
    {
      key: "run:19:failed",
      roomId: 1,
      roomName: "视觉房间",
      agentId: 3,
      agentName: "审查员",
      reason: "failed",
      section: "done",
      createdAt: NOW - 5 * HOUR,
      unreadCount: 0,
      interactionId: null,
      interactionStatus: null,
      runId: 19,
      snoozedUntil: null,
    },
  ],
  counts: { needsYou: 3, running: 1, snoozed: 1, done: 1 },
};

export const FIXTURES = {
  agents,
  groupRooms: [groupRoom],
  directRooms: [directRoom],
  messagesByRoom: {
    1: groupMessages,
    20: directMessages,
  },
  inbox,
  tasks,
  settings,
  providers: [provider],
  capabilities,
  zcodeModels,
  codexModels,
  binaries,
  acpRegistry,
  usage,
  prices,
  queue,
  files,
  contextPreview,
  remoteServer,
  remoteDevices,
  orchestration: { roomId: 1, paused: false },
  suggestion: { suggestion: null },
} as const;
