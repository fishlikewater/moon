/**
 * Moon 前后端共享契约类型的唯一来源。
 *
 * 领域类型（Agent / Room / Message / Task / AgentRun 等）集中定义于此，
 * 前后端禁止各自手写重复接口。
 *
 * 时间字段约定：所有 `*At` 时间字段统一为 epoch 毫秒数字（number），
 * 与 SQLite 的 INTEGER 列一一对应。
 */
export const SHARED_PACKAGE_NAME = "@moon/shared";

/** harness 类型枚举；`moder` / `zcode` / `codex` / `fake` 已实现，`kimi-code` 保留历史兼容，`acp` 走自定义注册表。 */
export type HarnessKind = "codex" | "zcode" | "moder" | "kimi-code" | "fake" | "acp";

/**
 * 智能体模型配置，序列化后存入 `agents.model_config_json`。
 * 具体字段语义由各 harness 适配器解释，未识别字段原样保留。
 */
export interface ModelConfig {
  model?: string;
  /** 模型支持的思考等级；留空表示使用模型默认。 */
  reasoningLevel?: string;
  /** ACP 会话模式（agent 宣告的 mode id）；运行时经 session/set_mode 下发，优先于房间权限映射。 */
  sessionMode?: string;
  /** 绑定的模型供应商 id（api_providers）；仅 harness=acp 允许携带。 */
  apiProviderId?: number;
  /** 候选模型；v1 最多一个，运行遇到可换路失败时切换一次。 */
  fallbacks?: ModelFallback[];
  [key: string]: unknown;
}

/**
 * 候选模型配置：与主模型同 harness，只覆盖模型相关字段。
 * 未识别的字段原样保留，由各 harness 适配器解释。
 */
export interface ModelFallback {
  model: string;
  /** 模型支持的思考等级；留空表示使用模型默认。 */
  reasoningLevel?: string;
  /** 模型提供方标识（harness 内部使用）；留空不继承主模型。 */
  providerId?: string;
  /** ACP 会话模式（agent 宣告的 mode id）。 */
  sessionMode?: string;
  /** 绑定的模型供应商 id（api_providers）；仅 harness=acp 允许携带。 */
  apiProviderId?: number;
  [key: string]: unknown;
}

/** harness 模型下拉中的一个可选项。 */
export interface HarnessModelOption {
  /** 前端 option 的稳定值；服务端按 providerId + modelId 无歧义生成。 */
  key: string;
  providerId: string;
  providerName: string;
  modelId: string;
  /** 该模型可选的思考等级；空数组表示未声明。 */
  reasoningLevels: string[];
  /** 模型默认思考等级；null 表示未声明。 */
  defaultReasoningLevel: string | null;
}

/** `GET /api/harnesses/:harness/models` 响应。 */
export interface HarnessModelCatalog {
  harness: HarnessKind;
  /** 是否成功读取到可选项；false 时仍可留空使用 harness 默认模型。 */
  available: boolean;
  models: HarnessModelOption[];
  /** 不可用原因；正常为 null。 */
  message: string | null;
}

/** 创建助手对话消息；assistant 内容不包含结构化草稿块。 */
export interface AgentBuilderMessage {
  role: "user" | "assistant";
  content: string;
}

/** 创建助手整理出的智能体草稿；空字符串表示该字段尚未确定。 */
export interface AgentDraft {
  name: string;
  persona: string;
  harness: HarnessKind;
  modelConfig: ModelConfig | null;
}

/** `POST /api/agent-builder/chat` 请求。 */
export interface AgentBuilderChatRequest {
  messages: AgentBuilderMessage[];
  /** 助手自身使用的模型配置；省略或 null 表示使用 harness 默认模型。 */
  assistantModelConfig?: ModelConfig | null;
  /** 驱动创建助手的 harness；省略按 moder，只支持 moder/zcode/codex/acp。 */
  assistantHarness?: HarnessKind;
  /** assistantHarness 为 acp 时必填：注册表条目 id。 */
  assistantCustomHarnessId?: number | null;
}

/** 创建助手单轮运行的元数据；不落库，只随响应展示。 */
export interface AgentBuilderRunInfo {
  status: "completed" | "failed";
  /** 实际请求的模型；使用 harness 默认模型时为 null。 */
  model: string | null;
  durationMs: number | null;
  tokenCount: number | null;
  toolCallCount: number | null;
  contextSize: number | null;
}

/** `POST /api/agent-builder/chat` 响应。 */
export interface AgentBuilderChatResponse {
  /** 已移除 `moon-agent-draft` 代码块的展示文本。 */
  reply: string;
  /** 本轮没有可解析草稿时为 null；前端应保留上一版草稿。 */
  draft: AgentDraft | null;
  /** 需要用户注意的校验提示，例如重名或模型不在目录中。 */
  notes: string[];
  /** 本轮运行的模型、耗时与用量。 */
  run: AgentBuilderRunInfo;
}

/** 内置智能体角色；当前只有房间主持人。 */
export type BuiltinAgentRole = "moderator";

/**
 * 自定义 ACP agent 注册表条目：一个可执行的本地 ACP 程序。
 *
 * `command` 是可执行文件路径或 PATH 可解析名称；`args` 原样传给进程。
 */
export interface CustomHarness {
  id: number;
  name: string;
  command: string;
  args: string[];
  /** 环境变量覆盖；与父进程环境合并后传给子进程。 */
  env: Record<string, string>;
  /** epoch 毫秒 */
  createdAt: number;
  /** 引用该定义的智能体数量；服务端实时统计。 */
  agentCount: number;
  /** 最近一次探测到的 ACP 能力；未探测为 null。 */
  capabilities: AcpCapabilities | null;
  /** 最近一次探测时间；未探测为 null。 */
  probedAt: number | null;
  /** 最近一次探测失败的分类原因；成功或未探测为 null。 */
  probeError: string | null;
  /** 最近一次探测失败时间；成功或未探测为 null。 */
  probeFailedAt: number | null;
  /** 最近一次 initialize 宣告的认证方式；从未宣告为空数组。 */
  authMethods: AcpAuthMethod[];
  /** 供应商桥接展示名（如 "Qoder CLI"）；由 command/args 查询期实时计算，不可桥接为 null。 */
  providerBridge: string | null;
}

/** `POST /api/custom-harnesses/:id/login` 响应；登录进程在可见终端中运行。 */
export interface CustomHarnessLoginResponse {
  pid: number;
  /** 供复制展示的完整登录命令。 */
  command: string;
}

/** ACP 预检问题：随探测错误响应的 details.issues 数组下发。 */
export interface AcpPreflightIssue {
  /** 稳定分类键：commandMissing / nodeMissing。 */
  kind: "commandMissing" | "nodeMissing";
  message: string;
}

/** ACP agent 自报的模式与模型能力快照。 */
export interface AcpCapabilities {
  models: AcpModelOption[];
  currentModelId: string | null;
  modes: AcpMode[];
  currentModeId: string | null;
  configOptions: AcpConfigOption[];
  /** initialize 宣告 `agentCapabilities.loadSession`。 */
  loadSession: boolean;
  /** initialize 宣告 `sessionCapabilities.systemPrompt`。 */
  nativeSystemPrompt: boolean;
  /** initialize 宣告的认证方式；旧快照为空数组。 */
  authMethods: AcpAuthMethod[];
}

/** ACP 认证方式类型：`agent` 由客户端调用 authenticate，`terminal` 在终端完成。 */
export type AcpAuthMethodKind = "agent" | "terminal";

/** agent 宣告的一种认证方式。 */
export interface AcpAuthMethod {
  id: string;
  name: string;
  /** 缺失 `type` 的旧声明按 `agent` 读取。 */
  kind: AcpAuthMethodKind;
  description: string | null;
  /** terminal 方式追加到已配置命令后的参数。 */
  args: string[];
  /** terminal 方式覆盖的环境变量。 */
  env: Record<string, string>;
  /** 服务端派生的可复制登录命令；无法派生时为 null。 */
  loginCommand: string | null;
}

export interface AcpMode {
  id: string;
  name: string;
}

export interface AcpModelOption {
  value: string;
  name: string;
}

export interface AcpConfigOption {
  id: string;
  name: string;
  category: string | null;
  /** ACP 的 `type` 字段；select 才带 options。 */
  optionType: string | null;
  currentValue: string | null;
  options: AcpConfigChoice[];
}

export interface AcpConfigChoice {
  value: string;
  name: string;
}

/** `POST /api/custom-harnesses/:id/probe` 响应。 */
export interface AcpProbeResponse {
  models: AcpModelOption[];
  modes: AcpMode[];
  configOptions: AcpConfigOption[];
  currentModelId: string | null;
  currentModeId: string | null;
  loadSession: boolean;
  nativeSystemPrompt: boolean;
  authMethods: AcpAuthMethod[];
  probedAt: number;
}

/** 一个 harness 的运行时能力声明。 */
export interface HarnessCapabilities {
  /** 能否在已有 harness 会话上继续。 */
  resume: boolean;
  /** 能否经独立通道传 system prompt；否则并入首条 prompt。 */
  nativeSystemPrompt: boolean;
  /** 协议是否支持运行中的反向审批请求。 */
  interactiveApproval: boolean;
  /** 能否表达房间的 plan/auto/full 权限模式。 */
  permissionModes: boolean;
  /** 能否由 Moon 选择模型。 */
  modelSelection: boolean;
  /** 能否由 Moon 设置思考等级。 */
  reasoningLevels: boolean;
  /** 能否把主目录之外的附加目录交给 agent。 */
  additionalDirectories: boolean;
}

export interface BuiltinHarnessCapabilities {
  kind: HarnessKind;
  capabilities: HarnessCapabilities;
}

export interface CustomHarnessCapabilities {
  id: number;
  name: string;
  /** 最近一次成功探测时间；未探测为 null。 */
  probedAt: number | null;
  capabilities: HarnessCapabilities;
}

/** `GET /api/harnesses/capabilities` 响应。 */
export interface HarnessCapabilityList {
  builtin: BuiltinHarnessCapabilities[];
  custom: CustomHarnessCapabilities[];
}

export interface CustomHarnessCreateInput {
  name: string;
  command: string;
  args?: string[];
  env?: Record<string, string>;
}

export type CustomHarnessUpdateInput = Partial<CustomHarnessCreateInput>;

/** 模型供应商协议；决定 spawn 注入的 env 键名组。 */
export type ProviderProtocol = "anthropic" | "openai";

/** 模型支持的输入类型全集（前端展示常量在 web 侧本地维护）。 */
export type ProviderModelInputType = "text" | "image" | "video";

/** 供应商下的一个模型及其高级属性（对齐 ZCode 桌面端模型管理的关键设置）。 */
export interface ProviderModel {
  id: string;
  name: string;
  /** 上下文窗口（tokens）；null 表示未设置。 */
  contextWindow: number | null;
  /** 支持的思考等级；空数组表示未配置。 */
  reasoningLevels: string[];
  /** 支持的输入类型；空数组视为仅文本。 */
  inputTypes: string[];
}

/** 模型供应商注册表条目。 */
export interface ApiProvider {
  id: number;
  name: string;
  protocol: ProviderProtocol;
  baseUrl: string;
  /** 本地明文存储（与 custom_harnesses.env 同一先例）。 */
  apiKey: string;
  enabled: boolean;
  models: ProviderModel[];
  /** 绑定该供应商的智能体数量；服务端实时统计。 */
  agentCount: number;
  /** epoch 毫秒 */
  createdAt: number;
  updatedAt: number;
}

export interface ApiProviderCreateInput {
  name: string;
  protocol: ProviderProtocol;
  baseUrl: string;
  apiKey?: string;
  enabled?: boolean;
  models?: ProviderModel[];
}

export type ApiProviderUpdateInput = Partial<ApiProviderCreateInput>;

/** 智能体启用状态；缺省按 active 处理（旧数据）。 */
export type AgentStatus = "active" | "paused";

export interface Agent {
  id: number;
  name: string;
  persona: string;
  harness: HarnessKind;
  modelConfig: ModelConfig | null;
  /** 非 null 表示系统内置智能体；内置主持人不可删除或改身份字段。 */
  builtinRole: BuiltinAgentRole | null;
  /** harness 为 acp 时指向自定义 ACP agent 注册表条目。 */
  customHarnessId: number | null;
  /** 智能体独立工作区；null 表示使用房间主工作区。 */
  workspaceDir: string | null;
  /**
   * 房间技能绑定：null/缺省表示全部技能，[] 表示不注入，
   * 数组表示只注入同名技能。
   */
  skills?: string[] | null;
  /** 启用状态；缺省视为 active。暂停后不再接受新运行。 */
  status?: AgentStatus;
  /** epoch 毫秒 */
  createdAt: number;
}

/** 例行任务最近一次调度结果；null 表示尚未运行。 */
export type AgentRoutineStatus =
  | "triggered"
  | "skipped_paused"
  | "skipped_busy"
  | "failed";

/** 成员级 cron 例行任务；roomId 固定指向该智能体的直聊。 */
export interface AgentRoutine {
  id: number;
  agentId: number;
  roomId: number;
  name: string;
  cron: string;
  prompt: string;
  enabled: boolean;
  /** 计划触发点（epoch 毫秒）；未运行过为 null。 */
  lastTriggeredAt: number | null;
  lastStatus: AgentRoutineStatus | null;
  lastError: string | null;
  /** 下一次到期时间（epoch 毫秒）。 */
  nextRunAt: number;
  createdAt: number;
  updatedAt: number;
}

/** 房间无 @ 时的响应模式：全部普通成员 / 仅 @ / 内置主持人接管。 */
export type RoomNoMentionMode = "all" | "mentioned" | "moderator";

/**
 * 房间类型：普通协作房间，或与单个智能体的一对一直聊。
 *
 * 直聊是隐藏的特制房间：不出现在房间列表，单成员、无主持人，无 @
 * 消息直接路由给唯一成员；展示名即「与 {agent.name} 对话」。
 */
export type RoomType = "group" | "direct";

export const ROOM_TYPES = ["group", "direct"] as const;

/**
 * 房间级 harness 权限模式。
 *
 * - `plan`：计划模式，只读规划；
 * - `auto`：自主模式，可在工作区读写与执行，危险操作由 harness 拦截；
 * - `full`：完全访问，无审批、无沙箱。
 *
 * 具体 CLI 参数由各 harness 适配器映射；Moon 层不实现应用级沙箱。
 */
export type RoomPermissionMode = "plan" | "auto" | "full";

export const ROOM_PERMISSION_MODES = ["plan", "auto", "full"] as const;

/** 新房间默认自主模式；已有房间由 v10 迁移保持为 `full`。 */
export const DEFAULT_ROOM_PERMISSION_MODE: RoomPermissionMode = "auto";

/** 远程设备的访问级别。 */
export type RemoteScope = "read_only" | "operable" | "full";

/** 已配对远程设备；服务端只返回元数据，不返回令牌。 */
export interface RemoteDevice {
  id: number;
  name: string;
  scope: RemoteScope;
  createdAt: number;
  lastSeenAt: number | null;
  revokedAt: number | null;
}

/** 本机创建的一次性配对码。 */
export interface PairingCode {
  code: string;
  /** epoch 毫秒。 */
  expiresAt: number;
}

/** 配对成功响应：令牌只出现这一次。 */
export interface PairingResponse {
  token: string;
  device: RemoteDevice;
}

/** 远程 TLS 监听状态；只暴露公钥信息。 */
export interface RemoteServerStatus {
  running: boolean;
  port: number | null;
  addresses: string[];
  /** 证书 DER 的 SHA-256，冒号分隔。 */
  fingerprint: string | null;
  /** 证书到期日（YYYY-MM-DD）。 */
  notAfter: string | null;
  /** 上次启动失败原因；运行正常时为 null。 */
  error: string | null;
}

/** 本机诊断聚合：各表计数。 */
export interface DiagnosticsCounts {
  agents: number;
  rooms: number;
  archivedRooms: number;
  messages: number;
  sessions: number;
  tasks: number;
  workflowRuns: number;
  agentRuns: number;
  queueJobs: number;
  pendingInteractions: number;
  orphanedInteractions: number;
}

/** `GET /api/diagnostics` 的响应；仅本机可访问。 */
export interface DiagnosticsResponse {
  version: string;
  /** 进程启动时间（epoch 毫秒）。 */
  startedAt: number;
  uptimeMs: number;
  storageRoot: string;
  /** 文件数据库路径；内存库为 null。 */
  dbPath: string | null;
  dbBytes: number;
  schemaVersion: number;
  counts: DiagnosticsCounts;
  /** 当前装配不提供远程监听时为 null。 */
  remoteServer: RemoteServerStatus | null;
}

/**
 * 服务端持久化的应用级设置。
 *
 * 主题、侧栏折叠等纯浏览器偏好仍在 localStorage，不在此契约内。
 */
export interface AppSettings {
  defaultRoomPermissionMode: RoomPermissionMode;
  defaultRoomDiscussionRounds: number;
  contextCompressionEnabled: boolean;
  contextBudgetChars: number;
  attachmentMaxFileBytes: number;
  attachmentMaxFilesPerMessage: number;
  /** 运行总时长上限（秒）；0 表示不限制。 */
  runTimeoutSecs: number;
  /** zcode 可执行文件覆盖；空字符串表示自动检测。 */
  zcodeBinPath: string;
  /** codex 可执行文件覆盖；空字符串表示自动检测。 */
  codexBinPath: string;
  /** 是否监听局域网远程访问；默认关闭。 */
  remoteAccessEnabled: boolean;
  /** 远程 TLS 监听端口。 */
  remoteAccessPort: number;
  /** 是否在成功聊天后生成「建议下一提示」；默认关闭。 */
  suggestNextPromptEnabled: boolean;
  /** 生成建议使用的供应商 id；0 表示未选择。 */
  suggestNextPromptProviderId: number;
  /** 生成建议使用的模型 id；空串表示未选择。 */
  suggestNextPromptModelId: string;
  /** 运行成功结束是否提示。 */
  notifyRunFinished: boolean;
  /** 运行失败是否提示。 */
  notifyRunFailed: boolean;
  /** 待处理交互是否提示。 */
  notifyNeedsYou: boolean;
  /** 是否同时发送桌面系统通知。 */
  notifyDesktopEnabled: boolean;
  /** 服务重启后是否自动续跑被中断的编排任务。 */
  autoResumeTasks: boolean;
}

/** 通知类型；前端按类型开关过滤。 */
export type NotificationKind = "run_finished" | "run_failed" | "needs_you";

/** `GET /api/notifications` 的单项；`key` 用于前端去重。 */
export interface NotificationItem {
  key: string;
  kind: NotificationKind;
  roomId: number;
  roomName: string;
  agentId: number;
  agentName: string;
  /** epoch 毫秒：运行结束时间或交互创建时间。 */
  createdAt: number;
}

export interface NotificationList {
  items: NotificationItem[];
  /** 本次结果的最新时间；没有项时回显 `since`。 */
  latestAt: number;
}

/** harness 可执行文件的解析来源。 */
export type HarnessBinarySource =
  | "configured"
  | "protocol"
  | "uninstall"
  | "app_paths"
  | "path"
  | "vendor_default"
  | "fallback";

export interface HarnessBinaryStatus {
  path: string;
  source: HarnessBinarySource;
  exists: boolean;
  searched: string[];
}

/** `GET /api/harnesses/binaries` 响应。 */
export interface HarnessBinariesResponse {
  zcode: HarnessBinaryStatus;
  codex: HarnessBinaryStatus;
  moder: HarnessBinaryStatus;
}

/** `GET /api/settings` 响应。 */
export interface AppSettingsResponse {
  settings: AppSettings;
}

export interface Room {
  id: number;
  name: string;
  /** 房间类型：group 普通房间；direct 智能体直聊（隐藏、单成员）。 */
  roomType: RoomType;
  /** 主工作目录，也是 harness 的运行 cwd。 */
  workspaceDir: string;
  /** 房间绑定的全部目录；第一个与 workspaceDir 相同。 */
  workspaceDirs: string[];
  /** 主持人必须是房间成员；内置主持人方案下始终指向内置主持人 */
  moderatorAgentId: number | null;
  /** 房间成员 id，按 id 升序（对应 `room_members`） */
  memberIds: number[];
  /** 无 @ 时的响应模式；API 缺省为 mentioned，新房间由前端选择 moderator。 */
  noMentionMode: RoomNoMentionMode;
  /** 单次讨论允许的最大轮数上限，1–50；主持人发起时可在该范围内选择。 */
  discussionMaxRounds: number;
  /** 房间级 harness 权限模式；所有成员、讨论与委派运行共用。 */
  permissionMode: RoomPermissionMode;
  /** epoch 毫秒 */
  createdAt: number;
  /** 最近一条消息时间（epoch 毫秒）；无消息为 null。仅 `GET /api/rooms` 列表响应填充，其余房间接口返回 null。 */
  lastActivityAt: number | null;
  /** 归档时间（epoch 毫秒）；null 或缺失表示未归档。 */
  archivedAt?: number | null;
}

/** 读位：`lastReadMessageId` 是未读判断的权威水位，`lastReadSeq` 仅用于展示。 */
export interface ReadState {
  lastReadSeq: number;
  lastReadMessageId: number;
  unreadCount: number;
}

/** 侧栏状态阶梯；服务端按 需要你 > 失败 > 进行中 > 完成未读 > 空闲 判定。 */
export type RoomStatus = "needs_you" | "failed" | "running" | "unread" | "idle";

/** `GET /api/rooms/overview` 的单项。 */
export interface RoomOverview {
  room: Room;
  status: RoomStatus;
  unreadCount: number;
  pendingInteractionCount: number;
  orphanedInteractionCount: number;
  lastReadSeq: number;
}

/** 收件箱原因；服务端派生，前端不推断。 */
export type InboxReason =
  | "collaboration_review"
  | "approval"
  | "question"
  | "failed"
  | "running"
  | "unread"
  | "review"
  | "blocked"
  | "candidate";

/** 收件箱分区：「现在该谁动」。 */
export type InboxSection = "needs_you" | "running" | "snoozed" | "done";

/** 收件箱里交互项的源状态。 */
export type InboxInteractionStatus =
  | "pending"
  | "resolved"
  | "cancelled"
  | "expired"
  | "orphaned"
  | "abandoned";

/** `GET /api/inbox` 的单项；`key` 是 done/snooze 的动作键。 */
export interface InboxItem {
  key: string;
  roomId: number;
  roomName: string;
  agentId: number | null;
  agentName: string | null;
  reason: InboxReason;
  section: InboxSection;
  createdAt: number;
  unreadCount: number;
  interactionId: number | null;
  interactionStatus: InboxInteractionStatus | null;
  runId: number | null;
  /** 任务验收/阻塞项的关联任务 */
  taskId?: number;
  /** 工作流等待/暂停/失败项的关联运行 */
  workflowRunId?: number;
  /** 来源候选项的关联候选 */
  candidateId?: number;
  /** 候选标题；仅来源候选携带 */
  title?: string;
  /** 候选摘要；仅来源候选携带 */
  summary?: string;
  snoozedUntil: number | null;
}

/** 四分区计数；侧栏只消费 `needsYou`。 */
export interface InboxCounts {
  needsYou: number;
  running: number;
  snoozed: number;
  done: number;
}

export interface InboxResponse {
  items: InboxItem[];
  counts: InboxCounts;
}

/**
 * 首次使用引导的完成度。
 *
 * 全部由服务端按数据库事实计算；客户端只按数值判断步骤是否完成。
 * 直聊与归档房间不计入房间数，内置主持人不计入智能体数。
 */
export interface OnboardingStatus {
  providers: number;
  agents: number;
  rooms: number;
  userMessages: number;
  firstRoomId: number | null;
}

/** 稍后处理的三档时长；v1 不支持自定义日期。 */
export type SnoozeUntil = "1h" | "tomorrow" | "next_week";

/** 房间讨论轮数上限的合法范围与默认值。 */
export const MIN_ROOM_DISCUSSION_ROUNDS = 1;
export const MAX_ROOM_DISCUSSION_ROUNDS = 50;
export const DEFAULT_ROOM_DISCUSSION_ROUNDS = 5;

/** 房间文件清单中的单个文件；path 相对所属根目录。 */
export interface RoomFileEntry {
  path: string;
  size: number;
  /** epoch 毫秒；无法读取时为 0。 */
  modifiedAt: number;
}

/** 一个可浏览的工作区根：房间工作区或成员智能体工作区。 */
export interface RoomFileRoot {
  /** 下载接口使用的根 id：`room-<index>` 或 `agent-<id>`。 */
  id: string;
  label: string;
  kind: "room" | "agent";
  agentId: number | null;
  path: string;
  files: RoomFileEntry[];
  /** 达到单根文件数上限时为 true，清单不是全量。 */
  truncated: boolean;
}

export interface RoomFiles {
  roomId: number;
  roots: RoomFileRoot[];
}

/** 房间主工作区中的一个技能；来自 `.agents/skills/<name>/SKILL.md`。 */
export interface SkillSummary {
  /** 技能目录名，不采用 SKILL.md frontmatter 中的 name。 */
  name: string;
  /** 一句话描述；无法解析时为空串。 */
  description: string;
  /** SKILL.md 的绝对路径（canonicalize 后）。 */
  path: string;
  /** SKILL.md 全文的 Unicode 字符数。 */
  chars: number;
}

/** `GET /api/rooms/{id}/skills` 的响应。 */
export interface RoomSkills {
  roomId: number;
  /** 房间主工作区目录。 */
  workspaceDir: string;
  /** 主工作区存在且是目录。 */
  available: boolean;
  /** `<workspaceDir>/.agents/skills` 存在且是目录。 */
  exists: boolean;
  /** 确定性排序（名称小写优先、原名次之）后的技能，最多 20 条。 */
  skills: SkillSummary[];
  /** 发现总数（截断前）。 */
  total: number;
  /** 超过 20 条或渲染索引超过 4096 字符时为 true。 */
  truncated: boolean;
  /** `render_skill_index` 渲染结果的字符数，不超过 4096。 */
  indexChars: number;
  /** 技能条数上限。 */
  limit: number;
  /** 单个 `SKILL.md` 字节上限。 */
  maxSkillBytes: number;
}

/** `GET /api/agents/{id}/skills?roomId=` 的响应。 */
export interface AgentSkills {
  agentId: number;
  roomId: number;
  /** 绑定：null 表示全部技能，[] 表示不注入，数组表示白名单。 */
  binding: string[] | null;
  /** 按绑定过滤后的房间技能。 */
  skills: RoomSkills;
}

/** `GET /api/rooms/{id}/skills/{name}` 的响应。 */
export interface SkillContent {
  name: string;
  /** SKILL.md 的绝对路径（canonicalize 后）。 */
  path: string;
  content: string;
  /** 全文的 Unicode 字符数。 */
  chars: number;
  /** 单文件字节上限。 */
  limit: number;
}


export type MessageSenderType = "user" | "agent" | "system";
export type MessageStatus = "final" | "streaming" | "failed";

/**
 * 消息用途。
 *
 * - `reply`：正式回复或系统/用户消息；参与上下文、讨论轮次与委派产出。
 * - `progress`：智能体执行期间的阶段总结；只用于展示，不进入其他智能体的上下文。
 */
export type MessageKind = "reply" | "progress";

/** 讨论生命周期状态；同一房间只允许一个 running 讨论。 */
export type DiscussionStatus = "running" | "completed" | "stopped" | "failed";

/** 讨论结束原因；running 时为 null。 */
export type DiscussionStopReason =
  | "all_voted_stop"
  | "moderator_decision"
  | "max_rounds"
  | "user_stop"
  | "participant_failed"
  | "moderator_failed"
  | "interrupted"
  | "internal_error";

/** 参与者对当前议题的立场。 */
export type DiscussionStance = "propose" | "support" | "oppose" | "question";

/** 参与者对本轮结束后是否继续讨论的投票。 */
export type DiscussionStopVote = "continue" | "stop";

/** 房间内一次有界讨论的持久化快照。 */
export interface Discussion {
  id: number;
  roomId: number;
  topic: string;
  status: DiscussionStatus;
  currentRound: number;
  maxRounds: number;
  /** 参与者按发言顺序排列，不含主持人。 */
  participantIds: number[];
  /** 发起讨论的主持人 id。 */
  createdByAgentId: number | null;
  stopReason: DiscussionStopReason | null;
  /** 主持人最终总结；未结束时为 null。 */
  summary: string | null;
  /** epoch 毫秒 */
  createdAt: number;
  /** epoch 毫秒 */
  updatedAt: number;
}

/** 消息所属讨论的轮次与结构化发言元数据。 */
export interface MessageDiscussion {
  discussionId: number;
  round: number;
  stance: DiscussionStance | null;
  /** 被回复消息 id；主持人裁决与系统消息为 null。 */
  replyToMessageId: number | null;
  stopVote: DiscussionStopVote | null;
  /** 参与者自己的停止理由；仅 stopVote 为 stop 时通常有值。 */
  stopReason: string | null;
}

export interface Message {
  id: number;
  roomId: number;
  /** 房间内严格递增的序号，跨房间独立计数 */
  seq: number;
  senderType: MessageSenderType;
  /** 仅 `senderType === "agent"` 时有值 */
  senderAgentId: number | null;
  status: MessageStatus;
  /** 消息用途；默认 `reply`，兼容旧数据与所有非运行消息。 */
  kind: MessageKind;
  /** 关联运行；仅智能体运行消息有值，历史消息为 null。 */
  runId: number | null;
  content: string;
  /** 关联任务；普通聊天为 null。任务时间线按此字段聚合。 */
  taskId: number | null;
  /** 普通消息的回复目标；讨论回复使用 discussion.replyToMessageId。 */
  replyToMessageId?: number | null;
  /** 讨论元数据；非讨论消息不携带该字段。 */
  discussion?: MessageDiscussion | null;
  /** 委派批次元数据；非委派消息不携带该字段。 */
  collaboration?: MessageCollaboration | null;
  /** 用户消息附件；旧数据可能缺省。 */
  attachments?: MessageAttachment[];
  /** 表情反应；旧数据可能缺省。 */
  reactions?: MessageReaction[];
  /** 所属话题根消息；主线消息缺省。 */
  threadRootId?: number | null;
  /** 作为话题根时的回复数；非根消息缺省或为 0。 */
  threadReplyCount?: number;
  /** 单条软删时间；已软删消息正文为空。 */
  deletedAt?: number | null;
  /** epoch 毫秒 */
  createdAt: number;
  /** 所属运行创建时间；用于将运行耗时与内容锚定后的 createdAt 解耦。 */
  runStartedAt?: number;
}

/** 话题面板响应：根消息与按时间排序的线程回复。 */
export interface ThreadMessages {
  root: Message;
  replies: Message[];
}

/** 清理预览：与执行共用服务端口径。 */
export interface MessageCleanupPreview {
  deleting: number;
  keeping: number;
  eligible: number;
  hidden: number;
}

/** 固定调色板内的消息表情反应。 */
export interface MessageReaction {
  emoji: string;
  /** 同一 emoji 的反应数；单用户产品通常为 1。 */
  count: number;
  /** 当前本地用户是否已添加该反应。 */
  reactedByMe: boolean;
}

/** 消息附件；磁盘路径只在服务端使用，不返回前端。 */
export interface MessageAttachment {
  id: number;
  name: string;
  mimeType: string;
  size: number;
  /** epoch 毫秒 */
  createdAt: number;
}

/** 委派批次生命周期；同一时刻同一房间只应有一个 running 批次。 */
export type CollaborationStatus =
  | "running"
  | "completed"
  | "stopped"
  | "failed";

/** 批次结束原因；running 时为 null。 */
export type CollaborationStopReason =
  | "moderator_stop"
  | "max_rounds"
  | "user_stop"
  | "interrupted"
  | "invalid_next_assignments"
  | "moderator_failed"
  | "internal_error";

/** 单条指派的生命周期。 */
export type CollaborationAssignmentStatus =
  | "queued"
  | "running"
  | "succeeded"
  | "failed"
  | "skipped";

/** 消息在批次中的角色；系统提示也归入批次便于轮次分组。 */
export type CollaborationMessageRole = "assignment" | "summary" | "system";

/** 批次内一条成员指派。 */
export interface CollaborationAssignment {
  id: number;
  batchId: number;
  round: number;
  agentId: number;
  instruction: string;
  status: CollaborationAssignmentStatus;
  runId: number | null;
  messageId: number | null;
  error: string | null;
  /** 实际运行开始时间；排队等待与等待用户时为空。 */
  startedAt: number | null;
  /** 第几次尝试；首次为 1，每次返工递增。 */
  attempt: number;
  /** 最近一次返工要求；无返工或已清空时为 null。 */
  feedback: string | null;
  /** epoch 毫秒 */
  createdAt: number;
  /** epoch 毫秒；未结束时为 null */
  finishedAt: number | null;
}

/** 主持人委派的一个有界批次。 */
export interface CollaborationBatch {
  id: number;
  roomId: number;
  moderatorAgentId: number;
  /** 触发批次的主持人回复之前那条用户消息。 */
  userMessageId: number;
  status: CollaborationStatus;
  currentRound: number;
  maxRounds: number;
  stopReason: CollaborationStopReason | null;
  /** 用户请求停止；当前轮结束后不再派发下一轮。 */
  stopRequested: boolean;
  /** 批次正在等待用户启动下一步或轮次复核。 */
  awaitingStep: boolean;
  /** 等待用户继续执行的指派；等待复核时为 null。 */
  pendingAssignmentId: number | null;
  /** 主持人最终汇总；未结束时为 null。 */
  summary: string | null;
  /** 正在生成或已生成当前轮汇总的主持人运行 id。 */
  reviewRunId: number | null;
  /** 按轮次与创建顺序排列。 */
  assignments: CollaborationAssignment[];
  /** epoch 毫秒 */
  createdAt: number;
  /** epoch 毫秒 */
  updatedAt: number;
}

/** 消息所属委派批次的轮次与角色。 */
export interface MessageCollaboration {
  batchId: number;
  round: number;
  role: CollaborationMessageRole;
}

/** 委派默认轮次上限与单轮最大指派数。 */
export const DEFAULT_COLLABORATION_MAX_ROUNDS = 3;
export const MAX_COLLABORATION_ASSIGNMENTS = 5;

/**
 * 房间状态快照单元：`unit` 决定领域对象类型，客户端据此分派。
 *
 * `snapshot` 始终是完整领域对象；客户端按 `updatedAt` 单调接受，
 * 避免补发或重拉后迟到的旧快照覆盖新值。
 */
export type RoomState =
  | { unit: "task"; snapshot: Task }
  | { unit: "discussion"; snapshot: Discussion }
  | { unit: "collaboration"; snapshot: CollaborationBatch };

/** 运行成功后由服务端生成的「建议下一提示」；只存在服务端内存。 */
export interface RoomSuggestion {
  roomId: number;
  /** 触发本次建议的运行 id；与最后一条回复不一致即视为过期。 */
  runId: number;
  text: string;
  /** epoch 毫秒。 */
  createdAt: number;
}

/**
 * 房间实时事件（WebSocket `/ws?roomId=<id>` 推送）。
 *
 * 前后端唯一契约来源；服务端只向订阅了该房间的连接广播。
 * 所有事件都带 `roomId`，客户端可据此丢弃跨房间的过期事件。
 */
export type RoomEvent =
  | {
      type: "run_started";
      roomId: number;
      runId: number;
      agentId: number;
      messageId: number;
      /** 已落库的 streaming 占位消息，客户端可直接插入列表 */
      message: Message;
    }
  | {
      /** 同一运行进入新阶段：旧阶段已落定为 progress，这条是新的 streaming 候选 */
      type: "message_started";
      roomId: number;
      runId: number;
      /** 已落库的 streaming 占位消息，客户端可直接插入列表 */
      message: Message;
    }
  | {
      type: "message_delta";
      roomId: number;
      messageId: number;
      /** 增量文本；客户端按 messageId 累积 */
      text: string;
      /** 占位消息首次产出内容时携带的内容时间锚；客户端据此更新消息时间 */
      createdAt?: number;
    }
  | {
      type: "message_final";
      roomId: number;
      /** 落定后的完整消息（用户消息、智能体回复、system 消息共用） */
      message: Message;
    }
  | {
      /** 服务端撤回了消息（`NO_REPLY` 静默运行的占位回复）；客户端移除该条 */
      type: "message_deleted";
      roomId: number;
      messageId: number;
      /** 占位消息所属运行；客户端据此清理运行态 */
      runId: number | null;
    }
  | {
      /** 某条消息的表情反应已切换；客户端只替换该消息的 reactions */
      type: "message_reactions_changed";
      roomId: number;
      messageId: number;
      reactions: MessageReaction[];
    }
  | {
      /**
       * 房间状态快照已提交；客户端按 `state.unit` 分派并整份替换本地快照。
       *
       * 快照一律是完整领域对象（不是半量 delta），断线补发与重同步后
       * 客户端都能靠单条事件自愈。
       */
      type: "state_changed";
      roomId: number;
      state: RoomState;
    }
  | {
      /** 运行期间产生一条可展示活动；客户端按 runId + seq 追加 */
      type: "run_activity";
      roomId: number;
      activity: RunActivity;
    }
  | {
      /** 运行等待人工审批；客户端展示卡片并通过 HTTP 接口提交决策 */
      type: "interaction_requested";
      roomId: number;
      runId: number;
      request: InteractionRequest;
    }
  | {
      /** 执行器提交了结构化汇报；任务卡片按最新一条展示 */
      type: "run_report";
      roomId: number;
      report: RunReport;
    }
  | {
      /** 审批已出结果（人工选择、自动策略、超时或取消） */
      type: "interaction_resolved";
      roomId: number;
      runId: number;
      interactionId: string;
      decision: InteractionDecision;
    }
  | {
      /** 纯聊天历史已清理；客户端应重新拉取消息列表 */
      type: "history_cleared";
      roomId: number;
    }
  | {
      /** 运行成功后生成了新的建议；客户端替换本地建议条 */
      type: "suggestion_updated";
      roomId: number;
      suggestion: RoomSuggestion;
    };

/** 人工交互类型；一期只产生权限审批。 */
export type InteractionKind = "permission" | "question";

/** 审批卡片上的一个可选项；`id` 提交时会原样回传。 */
export interface InteractionOption {
  id: string;
  label: string;
  description: string | null;
  /** 适配器原生类别，例如 `allow_once` / `deny` / `reject_once`。 */
  kind: string;
}

/** 一次待处理的人工交互。 */
export interface InteractionRequest {
  id: string;
  kind: InteractionKind;
  title: string;
  detail: string | null;
  options: InteractionOption[];
  /** epoch 毫秒；到点后服务端按取消处理 */
  expiresAt: number;
}

/** 用户或自动策略给出的审批结果。 */
export type InteractionDecision =
  | { type: "selected"; optionId: string }
  | { type: "answered"; text: string }
  | { type: "cancelled" }
  | { type: "declined" };

/** 交互的持久化状态；只允许从 pending 迁出，终态互斥。 */
export type InteractionStatus =
  | "pending"
  | "resolved"
  | "cancelled"
  | "expired"
  | "orphaned"
  | "abandoned";

/** 房间级交互记录；`id` 是持久化行 id，retry/abandon 路径参数使用。 */
export interface InteractionRecord {
  id: number;
  runId: number;
  request: InteractionRequest;
  status: InteractionStatus;
  createdAt: number;
  resolvedAt: number | null;
  /** 终态决策；外部提问（moon ask）用它回传答案 */
  decision?: InteractionDecision;
}

/** 客户端持有的实时水位：`seq` 只在同一个 `epoch`（服务端进程）内可比。 */
export interface RoomWatermark {
  epoch: number;
  seq: number;
}

/** 领域事件帧：`epoch`/`seq` 与事件字段平铺在同一个 JSON 对象里。 */
export type RoomEventFrame = RoomEvent & { epoch: number; seq: number };

/**
 * 服务端无法按水位补齐时的重同步信号：水位来自上一个服务端进程，
 * 或已早于回放窗口。不属于领域事件，因此不带 `epoch`/`seq`。
 */
export interface ResyncRequiredFrame {
  type: "resync_required";
  roomId: number;
}

export interface MessageCleanupResult {
  /** 实际删除的消息条数 */
  deleted: number;
  /** 因讨论/任务/委派记录保留而从聊天窗口隐藏的消息条数 */
  hidden: number;
  /** 实际删除的归档文件数 */
  artifactsDeleted: number;
  /** 实际删除附件磁盘文件数 */
  attachmentsDeleted: number;
}

export type RoomEventType = RoomEvent["type"];

export type TaskStatus =
  | "backlog"
  | "in_progress"
  | "review"
  | "done"
  | "blocked"
  | "cancelled";

/** 任务优先级；历史任务缺省 normal。 */
export type TaskPriority = "low" | "normal" | "high" | "urgent";

/**
 * 任务锚点：主持人创建任务时写入的目标、验收标准、验证方式与范围。
 * 借鉴 cowork-flow 的 decision-anchor，但不依赖其运行时。
 */
export interface TaskPlan {
  goal: string;
  acceptanceCriteria: string[];
  verification: string[];
  scope: string[];
}

export interface Task {
  id: number;
  roomId: number;
  title: string;
  description: string;
  status: TaskStatus;
  /** 优先级；历史任务缺省 normal。 */
  priority: TaskPriority;
  /** 指派的房间成员；未指派为 null。 */
  assigneeAgentId: number | null;
  /** 截止时间（epoch 毫秒）；未设置为 null。 */
  dueAt: number | null;
  /** 定时自动启动时间（epoch 毫秒）；仅 backlog 可设置，启动/取消后清除。 */
  scheduledAt: number | null;
  /** 结构化任务计划；手工创建的任务可以为 null。 */
  plan: TaskPlan | null;
  /** 主持人创建时记录发起者；手工任务为 null。 */
  createdByAgentId: number | null;
  /** epoch 毫秒 */
  createdAt: number;
  /** epoch 毫秒 */
  updatedAt: number;
  /** 任务专属 Git worktree 路径；未启用时为 null。 */
  worktreePath: string | null;
  /** 任务专属分支（`moon/task-<id>`）；与 worktreePath 同时有值。 */
  worktreeBranch: string | null;
  /** 来源类型（如 github）；手工任务为 null。 */
  sourceKind: string | null;
  /** 来源内稳定引用（如 issue:12）。 */
  sourceRef: string | null;
  /** 来源触发者（如 GitHub 登录名）。 */
  sourceActor: string | null;
  /** 创建时采用的确定性策略版本（SHA-256）。 */
  policyVersion: string | null;
  /** 任务规则文本；空串表示无额外规则。 */
  rules: string;
}

/** 任务与话题的订阅绑定；话题内人类发言会交付给任务执行器。 */
export interface TaskSubscription {
  id: number;
  taskId: number;
  threadRootId: number;
  createdAt: number;
}

/** 来源处理模式：关闭 / 仅观察（生成候选）/ 自动建任务。 */
export type SourceMode = "off" | "observe" | "auto";

/** 来源类型；v1 只有 GitHub 轮询。 */
export type SourceKind = "github";

/** GitHub 来源配置；响应里的 token 固定掩码为 `***`。 */
export interface SourceConfig {
  repo: string;
  token: string;
  pollSecs: number;
  allowlist: string[];
}

/** 来源轮询状态；后端持久化，前端只读展示。 */
export interface SourceState {
  lastIssueCreatedAt?: number;
  lastCommentCreatedAt?: number;
  lastPolledAt?: number;
  lastError?: string;
}

export interface Source {
  id: number;
  roomId: number;
  kind: SourceKind;
  name: string;
  config: SourceConfig;
  mode: SourceMode;
  rulesText: string;
  state: SourceState;
  createdAt: number;
  updatedAt: number;
}

/** 候选状态：待处理 / 已接受（已建任务）/ 已忽略。 */
export type IntakeCandidateStatus = "pending" | "accepted" | "ignored";

export interface IntakeCandidate {
  id: number;
  sourceId: number;
  sourceName: string;
  triggerId: number;
  roomId: number;
  status: IntakeCandidateStatus;
  taskId: number | null;
  title: string;
  summary: string;
  createdAt: number;
  decidedAt: number | null;
}

/** `POST /api/sources/{id}/poll` 的本轮统计。 */
export interface SourcePollReport {
  issues: number;
  comments: number;
  candidates: number;
  tasks: number;
  delivered: number;
  ignored: number;
  rateLimited: boolean;
  error?: string;
}

export interface SourcePollResponse {
  source: Source;
  report: SourcePollReport;
}

export interface SourceCandidateDecision {
  candidate: IntakeCandidate;
  task: Task | null;
}

/** 任务 worktree 状态；`exists=false` 表示未创建或已清理。 */
export interface WorktreeStatus {
  path: string;
  branch: string;
  exists: boolean;
  /** worktree 内有未提交改动。 */
  dirty: boolean;
}

export interface TaskEvent {
  id: number;
  taskId: number;
  /** 事件类型，如 `created`、`status_changed` */
  type: string;
  /** 解析后的 `payload_json`；无载荷时为 null */
  payload: Record<string, unknown> | null;
  /** epoch 毫秒 */
  createdAt: number;
}

export type RunStatus = "running" | "succeeded" | "failed" | "interrupted";

/** 执行器结构化汇报状态；`ready` 表示可验收，`dropped` 表示放弃。 */
export type RunReportState =
  | "progress"
  | "waiting"
  | "ready"
  | "blocked"
  | "failed"
  | "dropped";

/** 一次执行器汇报；只追加，最新一条为准。 */
export interface RunReport {
  id: number;
  runId: number;
  taskId: number | null;
  state: RunReportState;
  summary: string;
  detail: unknown | null;
  createdAt: number;
}

/** 运行失败分类；由服务端根据错误码与错误文本推断。 */
export type RunFailureKind =
  | "auth"
  | "quota"
  | "rate_limit"
  | "network"
  | "timeout"
  | "provider"
  | "config"
  | "harness"
  | "output"
  | "interrupted"
  | "unknown";

/** 一次模型尝试；运行详情按发生顺序返回全部尝试。 */
export interface ModelAttempt {
  /** 本次尝试使用的模型 id；未配置模型时为 null。 */
  model: string | null;
  /** 本次尝试的失败分类；成功尝试为 null。 */
  failureKind: RunFailureKind | null;
  /** 失败摘要；成功尝试为 null。 */
  error: string | null;
}

export interface AgentRun {
  id: number;
  roomId: number;
  agentId: number;
  /** 编排场景下关联任务；普通聊天为 null */
  taskId: number | null;
  status: RunStatus;
  prompt: string;
  result: string | null;
  error: string | null;
  /** 失败分类；成功运行与旧数据为 null。 */
  failureKind?: RunFailureKind | null;
  /** 本次运行使用的 harness 会话 ID；会话复用或首次建立会话时有值。 */
  harnessSessionId: string | null;
  /** harness 上报的 token 数；未知或旧运行缺省。 */
  tokenCount?: number | null;
  /** harness 上报的上下文大小；未知或旧运行缺省。 */
  contextSize?: number | null;
  /** 运行前检查点提交 SHA；非 Git 工作区或旧运行为 null。 */
  checkpointBefore?: string | null;
  /** 运行后检查点提交 SHA；非 Git 工作区或旧运行为 null。 */
  checkpointAfter?: string | null;
  /** 本次运行最终生效的模型 id；换路后为候选模型，旧运行或未配置模型缺省。 */
  modelId?: string | null;
  /** 最终生效模型的每百万 token 单价（美元 micros）；旧运行缺省。 */
  modelPriceMicros?: number | null;
  /** 本次运行的模型尝试链；旧数据缺省为空数组。 */
  modelAttempts?: ModelAttempt[] | null;
  /** epoch 毫秒 */
  createdAt: number;
  /** 终态时间；运行中为 null，epoch 毫秒 */
  finishedAt: number | null;
}

/** 用量时间范围内的总量；金额单位是美元 micros。 */
export interface UsageTotals {
  runs: number;
  runsWithUsage: number;
  tokens: number;
  costMicros: number;
  unpricedRuns: number;
}

/** 按模型/智能体/房间分组的一行。 */
export interface UsageGroup {
  key: string;
  label: string;
  runs: number;
  tokens: number;
  costMicros: number;
  unpricedRuns: number;
}

/** 按本地日期分组的一行。 */
export interface UsageDay {
  /** YYYY-MM-DD */
  day: string;
  runs: number;
  tokens: number;
  costMicros: number;
}

/** 用量聚合结果；成本按运行创建时的单价快照估算。 */
export interface UsageSummary {
  from: number;
  to: number;
  totals: UsageTotals;
  byModel: UsageGroup[];
  byAgent: UsageGroup[];
  byRoom: UsageGroup[];
  byDay: UsageDay[];
}

/** 模型单价；USD/百万 token 的整数 micros。 */
export interface ModelPrice {
  modelId: string;
  pricePerMillionMicros: number;
  updatedAt: number;
}

/** 发送前的上下文估算；与真实运行的房间历史压缩共用同一逻辑。 */
export interface ContextPreview {
  enabled: boolean;
  budgetChars: number;
  /** 压缩前，被考虑消息的正文与附件清单字符数。 */
  rawChars: number;
  /** 实际进入提示词的历史转录字符数（含更早未读摘要），不含当前指令。 */
  effectiveChars: number;
  /** 固定 ceil(chars / 4)，只用于展示。 */
  estimatedTokens: number;
  /** 实际纳入上下文的消息条数（含被摘要的更早未读）。 */
  includedMessages: number;
  /** 被压缩为摘要的消息条数（窗口内压缩 + 更早未读摘要）。 */
  compressedMessages: number;
  omittedMessages: number;
  /** 成员开启了会话复用；首次运行仍会 bootstrap 最近历史。 */
  sessionReused: boolean;
}

/** WebSocket 一次性票据；升级 `/ws` 前的短时凭据，用后即失效。 */
export interface WsTicketResponse {
  ticket: string;
}

/** 队列任务类型；讨论/委派/任务运行不可从队列取消。 */
export type QueueJobKind =
  | "chat"
  | "moderator"
  | "discussion"
  | "collaboration"
  | "task";

/** 任务状态：等待、运行中，以及运行结束后的终态。 */
export type QueueJobState =
  | "waiting"
  | "running"
  | "done"
  | "failed"
  | "skipped"
  | "cancelled";

/** 房间队列中的单个任务；运行中与终态 position 为 0，等待从 1 开始。 */
export interface QueueJob {
  id: number;
  roomId: number;
  agentId: number | null;
  label: string;
  kind: QueueJobKind;
  state: QueueJobState;
  position: number;
  enqueuedAt: number;
  startedAt: number | null;
  /** 终态落定时间；等待/运行中为 null。 */
  finishedAt: number | null;
  /** 失败摘要；成功、跳过与取消为 null。 */
  error: string | null;
  /** 触发本次运行的用户消息 id；chat/moderator 之外的任务为 null。 */
  messageId: number | null;
  /** 发言计划批次 id / 计划内序号 / 总条数；非计划任务为 null。 */
  batchId: number | null;
  batchIndex: number | null;
  batchTotal: number | null;
}

export interface QueueSnapshot {
  roomId: number;
  /** 暂停只阻止后续任务启动；运行中的任务不中断。 */
  paused: boolean;
  /** 房间仍有排队或运行中的任务；空队列但忙碌表示正在收尾。 */
  busy: boolean;
  jobs: QueueJob[];
}

/** 任务时间线条目类型：任务审计事件 / 消息 / harness 运行。 */
export type TaskTimelineEntryKind = "task_event" | "message" | "run";

/**
 * 任务时间线条目。
 *
 * 统一按 `createdAt` 升序；同一毫秒内按 `task_event → run → message`
 * 排序，再按各自 `id` 升序，保证前后端看到同一稳定次序。
 */
export type TaskTimelineEntry =
  | {
      kind: "task_event";
      /** 来源表 `task_events.id` */
      id: number;
      taskId: number;
      createdAt: number;
      event: TaskEvent;
    }
  | {
      kind: "message";
      /** 来源表 `messages.id` */
      id: number;
      taskId: number;
      createdAt: number;
      message: Message;
    }
  | {
      kind: "run";
      /** 来源表 `agent_runs.id` */
      id: number;
      taskId: number;
      createdAt: number;
      run: AgentRun;
    };

/** `GET /api/tasks/:id/timeline` 响应。 */
export interface TaskTimelineResponse {
  taskId: number;
  entries: TaskTimelineEntry[];
}

/** 运行活动类型：推理、工具调用、用量、审批与阶段状态。 */
export type RunActivityKind = "reasoning" | "tool" | "usage" | "approval" | "status";

/**
 * 一次 harness 运行期间的一条可展示活动。
 *
 * 运行期间广播前落库，进程重启后仍可从运行详情回看。
 * `seq` 在单个运行内从 1 递增，前端据此去重与排序。
 */
export interface RunActivity {
  runId: number;
  seq: number;
  kind: RunActivityKind;
  /** 简短标题，例如工具名或阶段名。 */
  title: string;
  /** 已由服务端截断的明细文本；没有明细时为 null。 */
  detail: string | null;
  /** 工具调用 id；前端按它配对同一调用的 start/end 活动。 */
  toolCallId?: string;
  /** 工具名；结构化字段，避免前端从标题解析。 */
  toolName?: string;
  /** 工具输入的 JSON 文本；超长时服务端存为截断后的 JSON 字符串。 */
  input?: string;
  /** 工具调用结果；运行中的 start 活动缺省。 */
  ok?: boolean;
  /** epoch 毫秒 */
  at: number;
}

/** 会话时间线的消息行视图：消息本体 + 投影派生字段。 */
export interface ChatMessageView {
  message: Message;
  /** 与上一条为同一发送者且无日期分隔时，不再重复头像与名称。 */
  isContinuation: boolean;
  /** 该消息所属运行；历史消息与用户消息为 null。 */
  runId: number | null;
  /** 所属运行的持续毫秒数；未知为 null。 */
  durationMs: number | null;
}

/** 会话时间线的活动组视图：一次运行的活动按 seq 排序后成组。 */
export interface ActivityView {
  runId: number;
  activities: readonly RunActivity[];
  /** 组内最早活动时间，用于插入排序。 */
  at: number;
}

/** 会话时间线条目类型：日期分隔 / 消息 / 活动组。 */
export type TimelineEntryKind = "date" | "message" | "activities";

/**
 * 会话时间线条目（房间与直聊共用）。
 *
 * 统一按投影顺序渲染；消息分支携带 `ChatMessageView`，活动组携带
 * `ActivityView`。interaction / queue / notice 等分支由对应功能任务追加。
 */
export type TimelineEntry =
  | {
      kind: "date";
      key: string;
      dayKey: string;
      at: number;
    }
  | ({ kind: "message"; key: string } & ChatMessageView)
  | ({ kind: "activities"; key: string } & ActivityView);

/** `GET /api/rooms/:id/runs/:runId` 响应。 */
export interface RunDetailResponse {
  run: AgentRun;
  /** 按 `seq` 升序；无活动时为空数组。 */
  activities: RunActivity[];
  /** 该运行产生的阶段总结与最终回复，按 seq 升序；旧运行可能为空。 */
  messages: Message[];
}

/** 单个文件在运行前后的改动；`status` 为 A/M/D。 */
export interface RunChangeFile {
  /** 仓库相对路径（`/` 分隔）。 */
  path: string;
  status: "A" | "M" | "D";
  /** 二进制文件没有行数统计。 */
  insertions: number | null;
  deletions: number | null;
  binary: boolean;
  /** 当前工作区中的字节数；文件已删除或不可读时为 null。 */
  size: number | null;
}

export type RunChangesAvailability = "available" | "unavailable";

/** 运行改动查询结果；不可用时 `reason` 说明原因。 */
export interface RunChanges {
  availability: RunChangesAvailability;
  reason: string | null;
  before: string | null;
  after: string | null;
  files: RunChangeFile[];
}

/** 房间内智能体会话状态；归档后不再被运行续接。 */
export type AgentSessionStatus = "active" | "archived";

/**
 * 房间内一个智能体的 harness 会话。
 *
 * 隔离键固定为 `(roomId, agentId)`：同一智能体在不同房间各自独立，
 * 跨房间不共享 sessionId 或本地存储。`storage_dir` 属于服务端内部路径，
 * 不进入对外响应。
 */
export interface AgentSession {
  id: number;
  roomId: number;
  agentId: number;
  harness: HarnessKind;
  /** harness 侧会话 ID（zcode `sess_*` / codex UUID）；首次运行解析前为 null。 */
  harnessSessionId: string | null;
  status: AgentSessionStatus;
  /** epoch 毫秒 */
  createdAt: number;
  /** 最近一次使用时间；从未使用时为 null，epoch 毫秒 */
  lastUsedAt: number | null;
  /** 最近一次使用该会话的运行 id；从未使用时为 null。 */
  lastRunId: number | null;
  /** 话题根消息；主线会话缺省或为 null。 */
  threadRootId?: number | null;
}

/** 房间成员的会话复用设置。 */
export interface RoomMemberSessionSettings {
  agentId: number;
  /** true 表示该成员在同一房间内的连续运行续接同一 harness 会话。 */
  reuseSession: boolean;
}

/** 全局会话总览：会话字段 + 房间与智能体名称；`GET /api/sessions` 元素。 */
export interface SessionOverview extends AgentSession {
  roomName: string;
  agentName: string;
}

/** `GET /api/rooms/:id/sessions` 响应。 */
export interface RoomSessionsResponse {
  /** 房间全部成员及其复用开关。 */
  members: RoomMemberSessionSettings[];
  /** 房间内全部会话（含归档），按创建顺序倒序。 */
  sessions: AgentSession[];
}

/** 适配器运行使用的会话上下文；不复用会话的运行不传。 */
export interface RunSessionContext {
  /** 已知 harness 会话 ID；null 表示本次运行需要建立新会话。 */
  harnessSessionId: string | null;
  /** 会话隔离存储目录（绝对路径，由服务层解析）。 */
  storageDir: string;
}

/** 脚本化工作流运行状态；`paused` 可恢复，其余为终态。 */
export type WorkflowRunStatus =
  | "running"
  | "paused"
  | "completed"
  | "stopped"
  | "failed"
  | "cancelled";

/** `GET /api/workflows` 元素；坏脚本仍出现，`valid=false` 且 `error` 说明原因。 */
export interface WorkflowDefinition {
  name: string;
  version: number;
  file: string;
  scriptHash: string;
  valid: boolean;
  error: string | null;
}

/** 工作流步骤原语；`ask`/`wait` 为等待步骤。 */
export type WorkflowStepKind = "step" | "agent" | "ask" | "wait";
export type WorkflowStepStatus = "running" | "waiting" | "done" | "failed";

/** 一次工作流运行中的命名步骤。 */
export interface WorkflowStep {
  id: number;
  runId: number;
  name: string;
  kind: WorkflowStepKind;
  status: WorkflowStepStatus;
  /** `ask` 的 `{question, options}` 或 `agent` 的 brief；等待界面据此渲染。 */
  input: unknown;
  result: unknown;
  error: string | null;
  startedAt: number;
  finishedAt: number | null;
}

/** 一次工作流运行。 */
export interface WorkflowRun {
  id: number;
  name: string;
  version: number;
  scriptHash: string;
  roomId: number;
  status: WorkflowRunStatus;
  title: string | null;
  payload: unknown;
  result: unknown;
  error: string | null;
  createdAt: number;
  updatedAt: number;
  endedAt: number | null;
  /** 由工作流触发器启动时关联的触发器 id。 */
  triggerId: number | null;
}

/** `GET /api/workflows/runs/:id` 响应。 */
export interface WorkflowRunDetail {
  run: WorkflowRun;
  steps: WorkflowStep[];
}

/** 房间级工作流触发器；不包含 token 或哈希。 */
export interface WorkflowTrigger {
  id: number;
  workflowName: string;
  /** 创建时固定的版本；脚本升级不改变既有触发器。 */
  version: number;
  roomId: number;
  name: string;
  createdAt: number;
  lastTriggeredAt: number | null;
  /** 终态回调地址；未配置为 null。签名密钥不回显。 */
  callbackUrl: string | null;
}

/** 创建触发器结果；明文 token 与回调签名密钥只在此响应出现一次。 */
export interface WorkflowTriggerCreated {
  trigger: WorkflowTrigger;
  token: string;
  callbackSecret?: string;
}

/** 创建触发器请求体。 */
export interface WorkflowTriggerCreateInput {
  name: string;
  workflowName: string;
  version?: number;
  callbackUrl?: string;
}

/** 终态回调投递记录；签名密钥字段不会出现在响应里。 */
export interface CallbackDelivery {
  id: number;
  roomId: number;
  hookKind: "webhook" | "workflow_trigger";
  hookId: number;
  targetKind: "task" | "workflow_run";
  targetId: number;
  url: string;
  payload: unknown;
  status: "pending" | "sent" | "failed";
  attempts: number;
  nextAt: number;
  lastError: string | null;
  createdAt: number;
  updatedAt: number;
}

/** 搜索范围；缺省 all 返回三类分组。 */
export type SearchKind = "all" | "messages" | "tasks" | "sessions";

/** 消息命中；`snippet` 用 \u0001/\u0002 标记命中区间。 */
export interface SearchMessageHit {
  messageId: number;
  roomId: number;
  roomName: string;
  roomType: RoomType;
  senderType: MessageSenderType;
  senderName: string | null;
  snippet: string;
  createdAt: number;
}

/** 任务命中；标题单独返回，片段可能来自描述。 */
export interface SearchTaskHit {
  taskId: number;
  roomId: number;
  roomName: string;
  roomType: RoomType;
  title: string;
  status: TaskStatus;
  snippet: string;
  updatedAt: number;
}

/** 会话命中；索引房间名、智能体名、harness 与会话 ID。 */
export interface SearchSessionHit {
  sessionId: number;
  roomId: number;
  roomName: string;
  roomType: RoomType;
  agentId: number;
  agentName: string;
  harness: HarnessKind;
  status: AgentSessionStatus;
  lastUsedAt: number | null;
  createdAt: number;
  snippet: string;
}

/** `GET /api/search` 响应；未请求的分组为空数组。 */
export interface SearchResponse {
  query: string;
  messages: SearchMessageHit[];
  tasks: SearchTaskHit[];
  sessions: SearchSessionHit[];
}

/** 富回答 tone 角色；前端映射到设计 token，协议不接受色值。 */
export type RichAnswerTone =
  | "neutral"
  | "positive"
  | "warning"
  | "danger"
  | "primary";

/** 指标卡条目。 */
export interface RichAnswerStatItem {
  label: string;
  value: string;
  hint?: string;
  tone?: RichAnswerTone;
}

/** 条形图数据点。 */
export interface RichAnswerChartItem {
  label: string;
  value: number;
}

/** 清单条目；done 只表达初始勾选状态。 */
export interface RichAnswerChecklistItem {
  text: string;
  done?: boolean;
}

export interface RichAnswerStatBlock {
  type: "stat";
  items: RichAnswerStatItem[];
}

export interface RichAnswerChartBlock {
  type: "chart";
  kind: "bar";
  title?: string;
  unit?: string;
  items: RichAnswerChartItem[];
}

export interface RichAnswerChecklistBlock {
  type: "checklist";
  title?: string;
  items: RichAnswerChecklistItem[];
}

export interface RichAnswerTableBlock {
  type: "table";
  columns: string[];
  rows: string[][];
}

export type RichAnswerBlock =
  | RichAnswerStatBlock
  | RichAnswerChartBlock
  | RichAnswerChecklistBlock
  | RichAnswerTableBlock;

/** `moon-answer` v1 文档；旧端按普通代码块原样显示。 */
export interface RichAnswerDocument {
  version: 1;
  blocks: RichAnswerBlock[];
}
