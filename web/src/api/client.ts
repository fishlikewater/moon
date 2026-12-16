import type {
  Agent,
  AgentBuilderChatRequest,
  AgentBuilderChatResponse,
  AgentRun,
  AgentRoutine,
  AgentSession,
  AgentSkills,
  AgentStatus,
  AcpProbeResponse,
  ApiProvider,
  ApiProviderCreateInput,
  ApiProviderUpdateInput,
  AppSettings,
  AppSettingsResponse,
  CollaborationBatch,
  ContextPreview,
  CustomHarness,
  CustomHarnessCreateInput,
  CustomHarnessLoginResponse,
  CustomHarnessUpdateInput,
  DiagnosticsResponse,
  Discussion,
  HarnessBinariesResponse,
  HarnessCapabilityList,
  HarnessKind,
  HarnessModelCatalog,
  InboxCounts,
  InboxItem,
  InboxResponse,
  InboxReason,
  InboxSection,
  NotificationList,
  OnboardingStatus,
  SnoozeUntil,
  InteractionRecord,
  InteractionRequest,
  InteractionStatus,
  Message,
  MessageAttachment,
  MessageCleanupPreview,
  MessageCleanupResult,
  MessageReaction,
  ModelConfig,
  ModelPrice,
  PairingCode,
  PairingResponse,
  QueueJob,
  QueueSnapshot,
  ReadState,
  RemoteDevice,
  RemoteScope,
  RemoteServerStatus,
  Room,
  RoomFiles,
  RoomOverview,
  RoomMemberSessionSettings,
  RoomPermissionMode,
  RoomNoMentionMode,
  RoomSkills,
  RoomSuggestion,
  RoomSessionsResponse,
  RoomType,
  RunActivity,
  RunDetailResponse,
  RunChanges,
  SearchKind,
  SearchResponse,
  SessionOverview,
  SkillContent,
  Source,
  SourceCandidateDecision,
  SourceKind,
  SourceMode,
  SourcePollResponse,
  Task,
  TaskPriority,
  TaskStatus,
  TaskSubscription,
  TaskTimelineResponse,
  ThreadMessages,
  UsageSummary,
  WorkflowDefinition,
  WorkflowRun,
  WorkflowRunDetail,
  WorkflowRunStatus,
  WorkflowStep,
  WorkflowStepKind,
  WorkflowStepStatus,
  WorkflowTrigger,
  WorkflowTriggerCreateInput,
  WorkflowTriggerCreated,
  WorktreeStatus,
  WsTicketResponse,
} from "@moon/shared";
import type { AcpRegistryPayload } from "../acpRegistryCatalog";
import { apiToken, apiUrl, clearDeviceToken } from "../runtime";

// 页面沿用从 API client 导入工作流类型的既有写法；类型本体在 @moon/shared。
export type {
  AgentSkills,
  RoomSkills,
  WorkflowDefinition,
  WorkflowRun,
  WorkflowRunDetail,
  WorkflowRunStatus,
  WorkflowStep,
  WorkflowStepKind,
  WorkflowStepStatus,
  WorkflowTrigger,
  WorkflowTriggerCreateInput,
  WorkflowTriggerCreated,
};

/**
 * 前端 API client。
 *
 * 服务端错误统一为 `{ error: { code, message } }`，这里解析后抛 `ApiError`，
 * 页面只负责展示 message 与按 code 做差异化处理，不各自解析响应。
 */
export interface AgentCreateInput {
  name: string;
  persona: string;
  harness: HarnessKind;
  modelConfig?: ModelConfig | null;
  /** harness 为 acp 时必填：指向自定义 ACP agent 注册表条目。 */
  customHarnessId?: number | null;
  /** 独立工作区；null 或空串表示使用房间主工作区。 */
  workspaceDir?: string | null;
}

export type AgentUpdateInput = Partial<AgentCreateInput> & {
  /** 仅普通智能体可用；内置主持人由服务端拒绝。 */
  status?: AgentStatus;
};

/** 例行任务创建/更新输入；创建时 name、cron、prompt 必填（服务端校验）。 */
export interface AgentRoutineInput {
  name?: string;
  cron?: string;
  prompt?: string;
  enabled?: boolean;
}

/** 单个工作方法/长期记忆文件。 */
export interface AgentProfileFile {
  path: string;
  content: string;
  /** 内容字符数；读取时被截断则等于 limit。 */
  chars: number;
  limit: number;
}

export interface AgentProfile {
  agentId: number;
  agentName: string;
  homeDir: string;
  rules: AgentProfileFile;
  memory: AgentProfileFile;
}

export interface AgentProfileUpdateInput {
  rules?: string;
  memory?: string;
}

/** 房间列表归档筛选：active 默认、archived 仅归档、all 全部。 */
export type RoomArchiveFilter = "active" | "archived" | "all";

export interface RoomCreateInput {
  name: string;
  /** 至少一个目录；第一个作为运行 cwd，其余作为附加目录。 */
  workspaceDirs: string[];
  memberIds?: number[];
  noMentionMode?: RoomNoMentionMode;
  discussionMaxRounds?: number;
  permissionMode?: RoomPermissionMode;
}

export type RoomUpdateInput = Partial<
  Pick<
    RoomCreateInput,
    "name" | "workspaceDirs" | "noMentionMode" | "discussionMaxRounds" | "permissionMode"
  >
>;

/**
 * 房间讨论轮数边界的本地副本。
 *
 * shared 包是 CommonJS 产物，web 构建不加载其运行时；这三个数值必须与
 * shared 的 MIN/MAX/DEFAULT_ROOM_DISCUSSION_ROUNDS 保持一致，服务端会再次校验。
 */
export const ROOM_DISCUSSION_ROUNDS = { min: 1, max: 50, fallback: 5 } as const;

export interface TaskCreateInput {
  title: string;
  description?: string;
  priority?: TaskPriority;
  /** 指派的房间成员；null 表示不指派。 */
  assigneeAgentId?: number | null;
  /** 截止时间（epoch 毫秒）；null 表示不设置。 */
  dueAt?: number | null;
  /** 定时自动启动时间（epoch 毫秒）；仅 backlog 可设置。 */
  scheduledAt?: number | null;
  /** 任务规则文本；最多 4000 字符。 */
  rules?: string;
}

/** 来源创建/更新输入；更新时 token 留空表示保持原令牌。 */
export interface SourceUpsertInput {
  name?: string;
  kind?: SourceKind;
  repo?: string;
  token?: string;
  pollSecs?: number;
  mode?: SourceMode;
  allowlist?: string[];
  rulesText?: string;
}

/** 任务可编辑字段补丁；省略的键保持不变，显式 null 清除可空字段。 */
export interface TaskUpdateInput {  title?: string;
  description?: string;
  priority?: TaskPriority;
  assigneeAgentId?: number | null;
  dueAt?: number | null;
  scheduledAt?: number | null;
  rules?: string;
}

/** 房间级暂停开关状态；`paused` 为服务端当前值（幂等接口）。 */
export interface OrchestrationPauseState {
  roomId: number;
  paused: boolean;
}

export class ApiError extends Error {
  readonly code: string;
  readonly status: number;

  constructor(
    status: number,
    code: string,
    message: string,
    options: { cause?: unknown } = {},
  ) {
    super(message, { cause: options.cause });
    this.name = "ApiError";
    this.code = code;
    this.status = status;
  }
}

interface ErrorBody {
  error: { code: string; message: string };
}

/** 401 事件：App 层监听后导航到配对页，client 不直接操作路由。 */
export const UNAUTHORIZED_EVENT = "moon:unauthorized";

/** 认证失败：清掉设备令牌并发事件；页面已挂载时由监听者跳转。 */
export function handleUnauthorized(): void {
  clearDeviceToken();
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent(UNAUTHORIZED_EVENT));
  }
}

function isErrorBody(value: unknown): value is ErrorBody {
  if (typeof value !== "object" || value === null) {
    return false;
  }
  const error = (value as { error?: unknown }).error;
  if (typeof error !== "object" || error === null) {
    return false;
  }
  const candidate = error as { code?: unknown; message?: unknown };
  return (
    typeof candidate.code === "string" && typeof candidate.message === "string"
  );
}

/**
 * 构造带凭据的请求头：复制既有头，令牌存在且未显式设置时追加
 * `Authorization: Bearer`。没有令牌时与普通请求保持一致。
 */
export function authorizedHeaders(init?: HeadersInit): Headers {
  const headers = new Headers(init);
  const token = apiToken();
  if (token !== null && !headers.has("Authorization")) {
    headers.set("Authorization", `Bearer ${token}`);
  }
  return headers;
}

/**
 * 带令牌的原始 `fetch`：用于图片与下载这类非 JSON 资源。
 *
 * 与 `requestJson` 不同，这里不解析错误体也不抛错，调用方按
 * `response.ok` 自行决定回退或提示。
 */
export function fetchAuthorized(
  input: string,
  init: RequestInit = {},
): Promise<Response> {
  return fetch(apiUrl(input), { ...init, headers: authorizedHeaders(init.headers) });
}

interface RequestOptions {
  /** 401 时是否清理令牌并通知导航；配对请求自身失败时不需要。 */
  authRedirect?: boolean;
}

async function requestJson<T>(
  path: string,
  init: RequestInit = {},
  options: RequestOptions = {},
): Promise<T> {
  const headers = authorizedHeaders(init.headers);
  const isFormData =
    typeof FormData !== "undefined" && init.body instanceof FormData;
  if (init.body !== undefined && !isFormData && !headers.has("Content-Type")) {
    headers.set("Content-Type", "application/json");
  }

  let response: Response;
  try {
    response = await fetch(apiUrl(path), { ...init, headers });
  } catch (cause) {
    throw new ApiError(
      0,
      "NETWORK_ERROR",
      "无法连接后端服务，请确认 API 已启动",
      { cause },
    );
  }

  if (response.status === 204) {
    return undefined as T;
  }

  // 响应体固定按 UTF-8 解析（fetch 规范的 JSON 解码行为）。
  const body: unknown = await response.json().catch(() => null);

  if (!response.ok) {
    if (response.status === 401 && options.authRedirect !== false) {
      handleUnauthorized();
    }
    const error = isErrorBody(body)
      ? body.error
      : {
          code: "HTTP_ERROR",
          message: `请求失败（HTTP ${response.status}）`,
        };
    throw new ApiError(response.status, error.code, error.message);
  }

  return body as T;
}

export const api = {
  access: {
    /** 换取一次性 WebSocket 票据；票据 60 秒有效且只能用一次。 */
    wsTicket: (): Promise<WsTicketResponse> =>
      requestJson<WsTicketResponse>("/api/ws-ticket", { method: "POST" }),
  },
  remote: {
    /** 用一次性配对码换取设备令牌；失败不触发全局 401 跳转。 */
    pair: (code: string, name: string): Promise<PairingResponse> =>
      requestJson<PairingResponse>(
        "/api/remote/pair",
        { method: "POST", body: JSON.stringify({ code, name }) },
        { authRedirect: false },
      ),
    /** 本机创建配对码；scope 决定新设备的权限级别。 */
    createPairing: (scope: RemoteScope): Promise<PairingCode> =>
      requestJson<PairingCode>("/api/remote/pairing", {
        method: "POST",
        body: JSON.stringify({ scope }),
      }),
    listDevices: (): Promise<RemoteDevice[]> =>
      requestJson<RemoteDevice[]>("/api/remote/devices"),
    revokeDevice: (id: number): Promise<void> =>
      requestJson<void>(`/api/remote/devices/${id}`, { method: "DELETE" }),
    /** 远程监听状态；仅本机可用。 */
    server: (): Promise<RemoteServerStatus> =>
      requestJson<RemoteServerStatus>("/api/remote/server"),
  },
  diagnostics: {
    /** 本机诊断聚合；远程设备会被服务端拒绝。 */
    get: (): Promise<DiagnosticsResponse> =>
      requestJson<DiagnosticsResponse>("/api/diagnostics"),
  },
  usage: {
    summary: (from: number, to: number): Promise<UsageSummary> =>
      requestJson<UsageSummary>(`/api/usage?from=${from}&to=${to}`),
    prices: {
      list: (): Promise<ModelPrice[]> =>
        requestJson<ModelPrice[]>("/api/usage/prices"),
      save: (modelId: string, pricePerMillionMicros: number): Promise<ModelPrice> =>
        requestJson<ModelPrice>("/api/usage/prices", {
          method: "PUT",
          body: JSON.stringify({ modelId, pricePerMillionMicros }),
        }),
      remove: (modelId: string): Promise<void> =>
        requestJson<void>(
          `/api/usage/prices?modelId=${encodeURIComponent(modelId)}`,
          { method: "DELETE" },
        ),
    },
  },
  settings: {
    get: (): Promise<AppSettingsResponse> =>
      requestJson<AppSettingsResponse>("/api/settings"),
    update: (patch: Partial<AppSettings>): Promise<AppSettings> =>
      requestJson<AppSettings>("/api/settings", {
        method: "PATCH",
        body: JSON.stringify(patch),
      }),
  },
  agents: {
    list: (): Promise<Agent[]> => requestJson<Agent[]>("/api/agents"),
    create: (input: AgentCreateInput): Promise<Agent> =>
      requestJson<Agent>("/api/agents", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    update: (id: number, input: AgentUpdateInput): Promise<Agent> =>
      requestJson<Agent>(`/api/agents/${id}`, {
        method: "PATCH",
        body: JSON.stringify(input),
      }),
    remove: (id: number): Promise<void> =>
      requestJson<void>(`/api/agents/${id}`, { method: "DELETE" }),
    /** 工作方法与长期记忆；只允许保存两个固定 section。 */
    profile: {
      get: (id: number): Promise<AgentProfile> =>
        requestJson<AgentProfile>(`/api/agents/${id}/profile`),
      update: (
        id: number,
        input: AgentProfileUpdateInput,
      ): Promise<AgentProfile> =>
        requestJson<AgentProfile>(`/api/agents/${id}/profile`, {
          method: "PUT",
          body: JSON.stringify(input),
        }),
    },
    /** 智能体直聊：GET 只读（未创建 404），POST 幂等创建。 */
    directChat: {
      get: (id: number): Promise<Room> =>
        requestJson<Room>(`/api/agents/${id}/direct-chat`),
      create: (id: number): Promise<Room> =>
        requestJson<Room>(`/api/agents/${id}/direct-chat`, {
          method: "POST",
        }),
    },
    /** 房间技能绑定：null 全部、[] 不注入、数组为白名单。 */
    skills: {
      get: (id: number, roomId: number): Promise<AgentSkills> =>
        requestJson<AgentSkills>(
          `/api/agents/${id}/skills?roomId=${roomId}`,
        ),
      update: (id: number, skills: string[] | null): Promise<Agent> =>
        requestJson<Agent>(`/api/agents/${id}/skills`, {
          method: "PUT",
          body: JSON.stringify({ skills }),
        }),
    },
    /** 成员级例行任务：创建时服务端负责直聊绑定与下一次触发时间。 */
    routines: {
      list: (id: number): Promise<AgentRoutine[]> =>
        requestJson<AgentRoutine[]>(`/api/agents/${id}/routines`),
      create: (id: number, input: AgentRoutineInput): Promise<AgentRoutine> =>
        requestJson<AgentRoutine>(`/api/agents/${id}/routines`, {
          method: "POST",
          body: JSON.stringify(input),
        }),
      update: (
        id: number,
        routineId: number,
        input: AgentRoutineInput,
      ): Promise<AgentRoutine> =>
        requestJson<AgentRoutine>(`/api/agents/${id}/routines/${routineId}`, {
          method: "PATCH",
          body: JSON.stringify(input),
        }),
      remove: (id: number, routineId: number): Promise<void> =>
        requestJson<void>(`/api/agents/${id}/routines/${routineId}`, {
          method: "DELETE",
        }),
    },
  },
  agentBuilder: {
    chat: (
      input: AgentBuilderChatRequest,
    ): Promise<AgentBuilderChatResponse> =>
      requestJson<AgentBuilderChatResponse>("/api/agent-builder/chat", {
        method: "POST",
        body: JSON.stringify(input),
      }),
  },
  harnesses: {
    models: (harness: HarnessKind): Promise<HarnessModelCatalog> =>
      requestJson<HarnessModelCatalog>(
        `/api/harnesses/${encodeURIComponent(harness)}/models`,
      ),
    binaries: (): Promise<HarnessBinariesResponse> =>
      requestJson<HarnessBinariesResponse>("/api/harnesses/binaries"),
    capabilities: (): Promise<HarnessCapabilityList> =>
      requestJson<HarnessCapabilityList>("/api/harnesses/capabilities"),
  },
  acpRegistry: {
    list: (): Promise<AcpRegistryPayload> =>
      requestJson<AcpRegistryPayload>("/api/acp-registry"),
  },
  customHarnesses: {
    list: (): Promise<CustomHarness[]> =>
      requestJson<CustomHarness[]>("/api/custom-harnesses"),
    get: (id: number): Promise<CustomHarness> =>
      requestJson<CustomHarness>(`/api/custom-harnesses/${id}`),
    create: (input: CustomHarnessCreateInput): Promise<CustomHarness> =>
      requestJson<CustomHarness>("/api/custom-harnesses", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    update: (id: number, input: CustomHarnessUpdateInput): Promise<CustomHarness> =>
      requestJson<CustomHarness>(`/api/custom-harnesses/${id}`, {
        method: "PATCH",
        body: JSON.stringify(input),
      }),
    remove: (id: number): Promise<void> =>
      requestJson<void>(`/api/custom-harnesses/${id}`, { method: "DELETE" }),
    probe: (id: number, timeoutSecs?: number): Promise<AcpProbeResponse> =>
      requestJson<AcpProbeResponse>(`/api/custom-harnesses/${id}/probe`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(
          timeoutSecs === undefined ? {} : { timeoutSecs },
        ),
      }),
    /** 打开可见终端运行服务端派生的登录命令。 */
    login: (id: number, methodId: string): Promise<CustomHarnessLoginResponse> =>
      requestJson<CustomHarnessLoginResponse>(
        `/api/custom-harnesses/${id}/login`,
        {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ methodId }),
        },
      ),
    /** 让 agent 在客户端完成认证；成功后返回最新能力快照。 */
    authenticate: (
      id: number,
      methodId?: string,
      timeoutSecs?: number,
    ): Promise<AcpProbeResponse> =>
      requestJson<AcpProbeResponse>(
        `/api/custom-harnesses/${id}/authenticate`,
        {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            ...(methodId === undefined ? {} : { methodId }),
            ...(timeoutSecs === undefined ? {} : { timeoutSecs }),
          }),
        },
      ),
  },
  apiProviders: {
    list: (): Promise<ApiProvider[]> =>
      requestJson<ApiProvider[]>("/api/api-providers"),
    get: (id: number): Promise<ApiProvider> =>
      requestJson<ApiProvider>(`/api/api-providers/${id}`),
    create: (input: ApiProviderCreateInput): Promise<ApiProvider> =>
      requestJson<ApiProvider>("/api/api-providers", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    update: (id: number, input: ApiProviderUpdateInput): Promise<ApiProvider> =>
      requestJson<ApiProvider>(`/api/api-providers/${id}`, {
        method: "PATCH",
        body: JSON.stringify(input),
      }),
    remove: (id: number): Promise<void> =>
      requestJson<void>(`/api/api-providers/${id}`, { method: "DELETE" }),
  },
  onboarding: {
    /** 首次使用四步完成度；全部来自服务端计数。 */
    status: (): Promise<OnboardingStatus> =>
      requestJson<OnboardingStatus>("/api/onboarding/status"),
    /** 创建或复用示例房间；返回完整房间供前端直接跳转。 */
    createSampleRoom: (): Promise<Room> =>
      requestJson<Room>("/api/onboarding/sample-room", { method: "POST" }),
  },
  inbox: {
    /** 完整收件箱；服务端已按分区排序。 */
    list: (): Promise<InboxResponse> => requestJson<InboxResponse>("/api/inbox"),
    /** 侧栏只需要计数，避免轮询整份列表。 */
    counts: (): Promise<InboxCounts> =>
      requestJson<InboxCounts>("/api/inbox/counts"),
    /** 标记完成；只写覆盖状态。 */
    done: (key: string): Promise<InboxItem> =>
      requestJson<InboxItem>(`/api/inbox/${encodeURIComponent(key)}/done`, {
        method: "POST",
      }),
    /** 稍后处理；到点后自动回原分区。 */
    snooze: (key: string, until: SnoozeUntil): Promise<InboxItem> =>
      requestJson<InboxItem>(`/api/inbox/${encodeURIComponent(key)}/snooze`, {
        method: "POST",
        body: JSON.stringify({ until }),
      }),
    /** 接受或忽略来源候选；接受会建任务并启动编排。 */
    decideCandidate: (
      candidateId: number,
      action: "accept" | "ignore",
    ): Promise<SourceCandidateDecision> =>
      requestJson<SourceCandidateDecision>(
        `/api/intake-candidates/${candidateId}/${action}`,
        { method: "POST" },
      ),
  },
  notifications: {
    /** 自 `since` 之后的运行结束、失败与待处理交互。 */
    list: (since: number): Promise<NotificationList> =>
      requestJson<NotificationList>(`/api/notifications?since=${since}`),
  },
  rooms: {
    /** 默认只拉普通房间；kind=direct 拉直聊列表；archived 缺省只拉活跃房间。 */
    list: (
      kind?: RoomType,
      archived: RoomArchiveFilter = "active",
    ): Promise<Room[]> => {
      const query = new URLSearchParams();
      if (kind !== undefined) {
        query.set("kind", kind);
      }
      if (archived === "archived") {
        query.set("archived", "1");
      } else if (archived === "all") {
        query.set("archived", "all");
      }
      const suffix = query.toString();
      return requestJson<Room[]>(
        suffix === "" ? "/api/rooms" : `/api/rooms?${suffix}`,
      );
    },
    create: (input: RoomCreateInput): Promise<Room> =>
      requestJson<Room>("/api/rooms", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    update: (id: number, input: RoomUpdateInput): Promise<Room> =>
      requestJson<Room>(`/api/rooms/${id}`, {
        method: "PATCH",
        body: JSON.stringify(input),
      }),
    get: (id: number): Promise<Room> =>
      requestJson<Room>(`/api/rooms/${id}`),
    remove: (id: number): Promise<void> =>
      requestJson<void>(`/api/rooms/${id}`, { method: "DELETE" }),
    /** 归档只收起房间，不删除消息与任务；重复归档幂等。 */
    archive: (id: number): Promise<Room> =>
      requestJson<Room>(`/api/rooms/${id}/archive`, { method: "POST" }),
    /** 恢复归档房间，重新出现在默认列表与派生结果中。 */
    restore: (id: number): Promise<Room> =>
      requestJson<Room>(`/api/rooms/${id}/restore`, { method: "POST" }),
    /** 当前「建议下一提示」；没有则为 null。 */
    suggestion: (id: number): Promise<{ suggestion: RoomSuggestion | null }> =>
      requestJson<{ suggestion: RoomSuggestion | null }>(
        `/api/rooms/${id}/suggestion`,
      ),
    /** 房间级交互记录；默认返回 pending + orphaned，供重连与无主卡片恢复。 */
    interactions: (
      id: number,
      statuses: InteractionStatus[] = ["pending", "orphaned"],
    ): Promise<InteractionRecord[]> =>
      requestJson<InteractionRecord[]>(
        `/api/rooms/${id}/interactions?status=${encodeURIComponent(statuses.join(","))}`,
      ),
    /** 用原运行的 prompt 重新运行该成员；返回新运行摘要。 */
    retryInteraction: (id: number, interactionId: number): Promise<AgentRun> =>
      requestJson<AgentRun>(
        `/api/rooms/${id}/interactions/${interactionId}/retry`,
        { method: "POST" },
      ),
    /** 放弃无主/过期/取消的交互；状态不符返回 409。 */
    abandonInteraction: (
      id: number,
      interactionId: number,
    ): Promise<{ abandoned: boolean; interactionId: number }> =>
      requestJson<{ abandoned: boolean; interactionId: number }>(
        `/api/rooms/${id}/interactions/${interactionId}/abandon`,
        { method: "POST" },
      ),
    /** 单房间读位与未读数。 */
    readState: (id: number): Promise<ReadState> =>
      requestJson<ReadState>(`/api/rooms/${id}/read-state`),
    /** 推进读位；只接受主线消息 id，seq 与未读数由服务端回填。 */
    markRead: (id: number, lastReadMessageId: number): Promise<ReadState> =>
      requestJson<ReadState>(`/api/rooms/${id}/read-state`, {
        method: "PATCH",
        body: JSON.stringify({ lastReadMessageId }),
      }),
    /** 房间概览：服务端状态阶梯、未读与交互计数。 */
    overview: (kind?: RoomType): Promise<RoomOverview[]> =>
      requestJson<RoomOverview[]>(
        kind === undefined
          ? "/api/rooms/overview"
          : `/api/rooms/overview?kind=${encodeURIComponent(kind)}`,
      ),
    /** 发送前上下文估算；与真实运行共用压缩逻辑。 */
    contextPreview: (
      id: number,
      agentId: number,
      instruction = "",
    ): Promise<ContextPreview> => {
      const query = new URLSearchParams({ agentId: String(agentId) });
      if (instruction !== "") {
        query.set("instruction", instruction);
      }
      return requestJson<ContextPreview>(
        `/api/rooms/${id}/context?${query.toString()}`,
      );
    },
    addMember: (id: number, agentId: number): Promise<Room> =>
      requestJson<Room>(`/api/rooms/${id}/members`, {
        method: "POST",
        body: JSON.stringify({ agentId }),
      }),
    removeMember: (id: number, agentId: number): Promise<Room> =>
      requestJson<Room>(`/api/rooms/${id}/members/${agentId}`, {
        method: "DELETE",
      }),
    /** 当前运行与排队任务快照；未开跑的聊天/主持人任务会在重启后恢复。 */
    queue: (id: number): Promise<QueueSnapshot> =>
      requestJson<QueueSnapshot>(`/api/rooms/${id}/queue`),
    /** 暂停/恢复房间队列；运行中的任务不中断，后续任务等待恢复。 */
    setQueuePaused: (id: number, paused: boolean): Promise<QueueSnapshot> =>
      requestJson<QueueSnapshot>(`/api/rooms/${id}/queue/pause`, {
        method: "PUT",
        body: JSON.stringify({ paused }),
      }),
    /** 取消仍在排队的普通聊天；运行中/不可取消返回 409。 */
    cancelQueueJob: (id: number, jobId: number): Promise<void> =>
      requestJson<void>(`/api/rooms/${id}/queue/${jobId}`, {
        method: "DELETE",
      }),
    /** 编辑排队中的纯文本用户消息；运行中 409，附件/回复引用 400。 */
    patchQueueJob: (
      id: number,
      jobId: number,
      content: string,
    ): Promise<QueueJob> =>
      requestJson<QueueJob>(`/api/rooms/${id}/queue/${jobId}`, {
        method: "PATCH",
        body: JSON.stringify({ content }),
      }),
    /** 把排队中的聊天/主持人任务移到队首。 */
    promoteQueueJob: (id: number, jobId: number): Promise<QueueSnapshot> =>
      requestJson<QueueSnapshot>(
        `/api/rooms/${id}/queue/${jobId}/promote`,
        { method: "POST" },
      ),
    /** 暂停时只放行下一条，队列保持暂停。 */
    stepQueue: (id: number): Promise<QueueSnapshot> =>
      requestJson<QueueSnapshot>(`/api/rooms/${id}/queue/step`, {
        method: "POST",
      }),
    /** 取消活动运行与全部等待任务，并取消暂停。 */
    stopAllQueue: (id: number): Promise<QueueSnapshot> =>
      requestJson<QueueSnapshot>(`/api/rooms/${id}/queue/stop-all`, {
        method: "POST",
      }),
    /** 等待任务与相邻等待任务交换一位。 */
    moveQueueJob: (
      id: number,
      jobId: number,
      direction: "up" | "down",
    ): Promise<QueueSnapshot> =>
      requestJson<QueueSnapshot>(`/api/rooms/${id}/queue/${jobId}/move`, {
        method: "POST",
        body: JSON.stringify({ direction }),
      }),
    /** 房间与成员智能体工作区的只读文件清单。 */
    files: (id: number): Promise<RoomFiles> =>
      requestJson<RoomFiles>(`/api/rooms/${id}/files`),
    /** 房间主工作区的完整技能目录；不受智能体绑定过滤。 */
    skills: {
      list: (id: number): Promise<RoomSkills> =>
        requestJson<RoomSkills>(`/api/rooms/${id}/skills`),
      /** 按目录名读取 SKILL.md 全文。 */
      read: (id: number, name: string): Promise<SkillContent> =>
        requestJson<SkillContent>(
          `/api/rooms/${id}/skills/${encodeURIComponent(name)}`,
        ),
      /** 删除技能目录；204 无响应体。 */
      remove: (id: number, name: string): Promise<void> =>
        requestJson<void>(
          `/api/rooms/${id}/skills/${encodeURIComponent(name)}`,
          { method: "DELETE" },
        ),
    },
    /** 外部来源：GitHub 轮询、候选与立即检查。 */
    sources: {
      list: (id: number): Promise<Source[]> =>
        requestJson<Source[]>(`/api/rooms/${id}/sources`),
      create: (id: number, input: SourceUpsertInput): Promise<Source> =>
        requestJson<Source>(`/api/rooms/${id}/sources`, {
          method: "POST",
          body: JSON.stringify(input),
        }),
      update: (id: number, input: SourceUpsertInput): Promise<Source> =>
        requestJson<Source>(`/api/sources/${id}`, {
          method: "PATCH",
          body: JSON.stringify(input),
        }),
      remove: (id: number): Promise<void> =>
        requestJson<void>(`/api/sources/${id}`, { method: "DELETE" }),
      /** 立即检查；返回最新来源与本轮统计。 */
      poll: (id: number): Promise<SourcePollResponse> =>
        requestJson<SourcePollResponse>(`/api/sources/${id}/poll`, {
          method: "POST",
        }),
    },
  },
  sessions: {
    /** 全部房间的会话总览（含已归档），带房间名与智能体名。 */
    listAll: (): Promise<SessionOverview[]> =>
      requestJson<SessionOverview[]>("/api/sessions"),
    /** 房间会话列表与成员复用设置；含已归档会话。 */
    list: (roomId: number): Promise<RoomSessionsResponse> =>
      requestJson<RoomSessionsResponse>(`/api/rooms/${roomId}/sessions`),
    /** 设置成员是否复用会话；非成员返回 404。 */
    setReuse: (
      roomId: number,
      agentId: number,
      reuseSession: boolean,
    ): Promise<RoomMemberSessionSettings> =>
      requestJson<RoomMemberSessionSettings>(
        `/api/rooms/${roomId}/members/${agentId}/session-settings`,
        {
          method: "PUT",
          body: JSON.stringify({ reuseSession }),
        },
      ),
    /** 归档：保留存储，下次运行新建会话；房间忙时 409。 */
    archive: (roomId: number, sessionId: number): Promise<AgentSession> =>
      requestJson<AgentSession>(
        `/api/rooms/${roomId}/sessions/${sessionId}/archive`,
        { method: "POST" },
      ),
    /** 删除：记录与本地存储一起移除；房间忙时 409。 */
    remove: (roomId: number, sessionId: number): Promise<void> =>
      requestJson<void>(`/api/rooms/${roomId}/sessions/${sessionId}`, {
        method: "DELETE",
      }),
  },
  search: {
    /** 全文检索；空查询由服务端直接返回空分组，signal 用于取消过期请求。 */
    query: (
      q: string,
      options: {
        kind?: SearchKind;
        roomId?: number;
        limit?: number;
        signal?: AbortSignal;
      } = {},
    ): Promise<SearchResponse> => {
      const params = new URLSearchParams({ q });
      if (options.kind !== undefined) {
        params.set("kind", options.kind);
      }
      if (options.roomId !== undefined) {
        params.set("roomId", String(options.roomId));
      }
      if (options.limit !== undefined) {
        params.set("limit", String(options.limit));
      }
      return requestJson<SearchResponse>(`/api/search?${params.toString()}`, {
        signal: options.signal,
      });
    },
  },
  messages: {
    list: (roomId: number): Promise<Message[]> =>
      requestJson<Message[]>(`/api/rooms/${roomId}/messages`),
    /** 202：用户消息已接受，智能体回复经 WebSocket 推送；200：幂等重放。 */
    send: (
      roomId: number,
      content: string,
      attachmentIds: number[] = [],
      replyToId: number | null = null,
      idempotencyKey: string | null = null,
      threadRootId: number | null = null,
    ): Promise<{ userMessage: Message; idempotentReplay?: boolean }> =>
      requestJson<{ userMessage: Message; idempotentReplay?: boolean }>(
        `/api/rooms/${roomId}/messages`,
        {
          method: "POST",
          body: JSON.stringify({
            content,
            ...(attachmentIds.length === 0 ? {} : { attachmentIds }),
            ...(replyToId === null ? {} : { replyToId }),
            ...(idempotencyKey === null ? {} : { idempotencyKey }),
            ...(threadRootId === null ? {} : { threadRootId }),
          }),
        },
      ),
    /** 话题根与线程回复；不受主线清理水位影响。 */
    thread: (roomId: number, messageId: number): Promise<ThreadMessages> =>
      requestJson<ThreadMessages>(
        `/api/rooms/${roomId}/messages/${messageId}/thread`,
      ),
    /** 单条软删；仅纯聊天最终消息，回复与根关系保留。 */
    remove: (roomId: number, messageId: number): Promise<Message> =>
      requestJson<Message>(
        `/api/rooms/${roomId}/messages/${messageId}`,
        { method: "DELETE" },
      ),
    /** 恢复软删消息；取审计原文回填，未删除时幂等返回。 */
    restore: (roomId: number, messageId: number): Promise<Message> =>
      requestJson<Message>(
        `/api/rooms/${roomId}/messages/${messageId}/restore`,
        { method: "POST" },
      ),
    /** 切换固定调色板内的表情反应，返回该消息的最新反应。 */
    toggleReaction: (
      roomId: number,
      messageId: number,
      emoji: string,
    ): Promise<{ reactions: MessageReaction[] }> =>
      requestJson<{ reactions: MessageReaction[] }>(
        `/api/rooms/${roomId}/messages/${messageId}/reactions`,
        {
          method: "POST",
          body: JSON.stringify({ emoji }),
        },
      ),
    /** 清理预览：与服务端执行共用 keepRecent 口径。 */
    cleanupPreview: (
      roomId: number,
      keepRecent: number,
    ): Promise<MessageCleanupPreview> =>
      requestJson<MessageCleanupPreview>(
        `/api/rooms/${roomId}/messages/cleanup/preview?keepRecent=${keepRecent}`,
      ),
    /** 清理纯聊天历史；keepRecent=0 表示全部清理。 */
    cleanup: (
      roomId: number,
      keepRecent: number,
    ): Promise<MessageCleanupResult> =>
      requestJson<MessageCleanupResult>(
        `/api/rooms/${roomId}/messages/cleanup`,
        {
          method: "POST",
          body: JSON.stringify({ keepRecent }),
        },
      ),
  },
  attachments: {
    upload: (roomId: number, file: File): Promise<MessageAttachment> => {
      const form = new FormData();
      form.append("file", file, file.name);
      return requestJson<MessageAttachment>(
        `/api/rooms/${roomId}/attachments`,
        { method: "POST", body: form },
      );
    },
    url: (id: number): string => apiUrl(`/api/attachments/${id}`),
    remove: (id: number): Promise<void> =>
      requestJson<void>(`/api/attachments/${id}`, { method: "DELETE" }),
  },
  runs: {
    /** 所有运行中的运行；用于侧栏运行点。 */
    active: (): Promise<AgentRun[]> =>
      requestJson<AgentRun[]>("/api/runs/active"),
    /** 请求停止运行；非 running 运行幂等返回当前记录。 */
    cancel: (roomId: number, runId: number): Promise<AgentRun> =>
      requestJson<AgentRun>(`/api/rooms/${roomId}/runs/${runId}/cancel`, {
        method: "POST",
      }),
    /** 房间最近运行，按创建时间倒序；活动通过房间历史活动端点读取。 */
    list: (roomId: number, limit = 20): Promise<AgentRun[]> =>
      requestJson<AgentRun[]>(`/api/rooms/${roomId}/runs?limit=${limit}`),
    /** 当前房间主线可见消息关联运行的历史活动，按 runId、seq 升序。 */
    activities: (roomId: number): Promise<RunActivity[]> =>
      requestJson<RunActivity[]>(`/api/rooms/${roomId}/run-activities`),
    /** 单次运行详情：指令、结果、错误、消息与持久化活动（与内存快照合并）。 */
    detail: (roomId: number, runId: number): Promise<RunDetailResponse> =>
      requestJson<RunDetailResponse>(`/api/rooms/${roomId}/runs/${runId}`),
    /** 该运行仍在等待的审批；运行结束返回空数组。 */
    interactions: (
      roomId: number,
      runId: number,
    ): Promise<InteractionRequest[]> =>
      requestJson<InteractionRequest[]>(
        `/api/rooms/${roomId}/runs/${runId}/interactions`,
      ),
    /** 提交审批决策；未知或已处理的交互返回 409。 */
    resolveInteraction: (
      roomId: number,
      runId: number,
      interactionId: string,
      decision: { action: "select"; optionId: string } | { action: "cancel" },
    ): Promise<{ resolved: boolean }> =>
      requestJson<{ resolved: boolean }>(
        `/api/rooms/${roomId}/runs/${runId}/interactions`,
        {
          method: "POST",
          body: JSON.stringify({ interactionId, ...decision }),
        },
      ),
    /** 该运行的文件改动；没有检查点时返回 unavailable。 */
    changes: (roomId: number, runId: number): Promise<RunChanges> =>
      requestJson<RunChanges>(
        `/api/rooms/${roomId}/runs/${runId}/changes`,
      ),
    /** 运行产出文件的下载地址；只拼接地址，不发请求。 */
    outputUrl: (roomId: number, runId: number, path: string): string =>
      `/api/rooms/${roomId}/runs/${runId}/outputs/download?path=${encodeURIComponent(path)}`,
    /** 回退到运行前快照；运行中或没有检查点返回 409。 */
    revert: (roomId: number, runId: number): Promise<{ reverted: string[] }> =>
      requestJson<{ reverted: string[] }>(
        `/api/rooms/${roomId}/runs/${runId}/revert`,
        { method: "POST" },
      ),
  },
  discussions: {
    /** 房间最新讨论；没有讨论时返回 null。 */
    latest: (roomId: number): Promise<Discussion | null> =>
      requestJson<Discussion | null>(
        `/api/rooms/${roomId}/discussions/latest`,
      ),
    /** 用户手动停止当前讨论；已结束时幂等返回最新快照。 */
    stop: (roomId: number, discussionId: number): Promise<Discussion> =>
      requestJson<Discussion>(
        `/api/rooms/${roomId}/discussions/${discussionId}/stop`,
        { method: "POST" },
      ),
    /** 续跑失败讨论：沿用原讨论从断点继续，不新建讨论。 */
    resume: (roomId: number, discussionId: number): Promise<Discussion> =>
      requestJson<Discussion>(
        `/api/rooms/${roomId}/discussions/${discussionId}/resume`,
        { method: "POST" },
      ),
  },
  collaborations: {
    /** 房间最新委派批次；没有批次时返回 null。 */
    latest: (roomId: number): Promise<CollaborationBatch | null> =>
      requestJson<CollaborationBatch | null>(
        `/api/rooms/${roomId}/collaborations/latest`,
      ),
    /** 停止当前批次；已结束时幂等返回最新快照。 */
    stop: (roomId: number, batchId: number): Promise<CollaborationBatch> =>
      requestJson<CollaborationBatch>(
        `/api/rooms/${roomId}/collaborations/${batchId}/stop`,
        { method: "POST" },
      ),
    /** 继续待执行步骤；本轮无待执行步骤时启动主持人复核。 */
    continueBatch: (
      roomId: number,
      batchId: number,
    ): Promise<CollaborationBatch> =>
      requestJson<CollaborationBatch>(
        `/api/rooms/${roomId}/collaborations/${batchId}/continue`,
        { method: "POST" },
      ),
    /** 跳过当前待执行步骤。 */
    skipStep: (roomId: number, batchId: number): Promise<CollaborationBatch> =>
      requestJson<CollaborationBatch>(
        `/api/rooms/${roomId}/collaborations/${batchId}/skip`,
        { method: "POST" },
      ),
    /** 返工当前轮最近一个终态步骤。 */
    reworkStep: (
      roomId: number,
      batchId: number,
      note?: string,
    ): Promise<CollaborationBatch> =>
      requestJson<CollaborationBatch>(
        `/api/rooms/${roomId}/collaborations/${batchId}/rework`,
        {
          method: "POST",
          body: JSON.stringify({ note: note ?? null }),
        },
      ),
  },
  workflows: {
    definitions: (): Promise<WorkflowDefinition[]> =>
      requestJson<WorkflowDefinition[]>("/api/workflows"),
    listRuns: (roomId?: number, limit?: number): Promise<WorkflowRun[]> => {
      const params = new URLSearchParams();
      if (roomId !== undefined) {
        params.set("roomId", String(roomId));
      }
      if (limit !== undefined) {
        params.set("limit", String(limit));
      }
      const query = params.toString();
      return requestJson<WorkflowRun[]>(
        `/api/workflows/runs${query ? `?${query}` : ""}`,
      );
    },
    getRun: (id: number): Promise<WorkflowRunDetail> =>
      requestJson<WorkflowRunDetail>(`/api/workflows/runs/${id}`),
    /** 启动运行；payload 为任意 JSON，缺省 null。 */
    start: (
      name: string,
      roomId: number,
      payload?: unknown,
    ): Promise<WorkflowRun> =>
      requestJson<WorkflowRun>(
        `/api/workflows/${encodeURIComponent(name)}/runs`,
        { method: "POST", body: JSON.stringify({ roomId, payload }) },
      ),
    resume: (id: number): Promise<WorkflowRun> =>
      requestJson<WorkflowRun>(`/api/workflows/runs/${id}/resume`, {
        method: "POST",
      }),
    cancel: (id: number): Promise<WorkflowRun> =>
      requestJson<WorkflowRun>(`/api/workflows/runs/${id}/cancel`, {
        method: "POST",
      }),
    /** 回答等待中的 ask 步骤，随后自动继续运行。 */
    answer: (id: number, step: string, answer: unknown): Promise<WorkflowRun> =>
      requestJson<WorkflowRun>(`/api/workflows/runs/${id}/answer`, {
        method: "POST",
        body: JSON.stringify({ step, answer }),
      }),
    /** 向等待中的 wait 步骤发送信号，随后自动继续运行。 */
    signal: (id: number, name: string, payload?: unknown): Promise<WorkflowRun> =>
      requestJson<WorkflowRun>(`/api/workflows/runs/${id}/signal`, {
        method: "POST",
        body: JSON.stringify({ name, payload }),
      }),
  },
  workflowTriggers: {
    list: (roomId: number): Promise<WorkflowTrigger[]> =>
      requestJson<WorkflowTrigger[]>(
        `/api/rooms/${roomId}/workflow-triggers`,
      ),
    create: (
      roomId: number,
      input: WorkflowTriggerCreateInput,
    ): Promise<WorkflowTriggerCreated> =>
      requestJson<WorkflowTriggerCreated>(
        `/api/rooms/${roomId}/workflow-triggers`,
        { method: "POST", body: JSON.stringify(input) },
      ),
    remove: (id: number): Promise<void> =>
      requestJson<void>(`/api/workflow-triggers/${id}`, { method: "DELETE" }),
  },
  tasks: {
    list: (roomId: number): Promise<Task[]> =>
      requestJson<Task[]>(`/api/rooms/${roomId}/tasks`),
    create: (roomId: number, input: TaskCreateInput): Promise<Task> =>
      requestJson<Task>(`/api/rooms/${roomId}/tasks`, {
        method: "POST",
        body: JSON.stringify(input),
      }),
    /** 更新可编辑字段；非法定时/指派返回 400，任务不存在 404。 */
    update: (taskId: number, input: TaskUpdateInput): Promise<Task> =>
      requestJson<Task>(`/api/tasks/${taskId}`, {
        method: "PATCH",
        body: JSON.stringify(input),
      }),
    /** 受控流转；非法迁移由服务端返回 409 INVALID_TRANSITION。 */
    updateStatus: (taskId: number, status: TaskStatus): Promise<Task> =>
      requestJson<Task>(`/api/tasks/${taskId}/status`, {
        method: "PATCH",
        body: JSON.stringify({ status }),
      }),
    /** 启动主持人编排：202 表示已异步启动，进展经 WS 推送。 */
    activate: (taskId: number): Promise<Task> =>
      requestJson<Task>(`/api/tasks/${taskId}/activate`, {
        method: "POST",
      }),
    /** 完整历史时间线：任务事件 + 任务关联消息 + 运行记录，按时间升序。 */
    timeline: (taskId: number): Promise<TaskTimelineResponse> =>
      requestJson<TaskTimelineResponse>(`/api/tasks/${taskId}/timeline`),
    /** 任务 worktree 状态；未启用时 exists=false。 */
    worktree: (taskId: number): Promise<WorktreeStatus> =>
      requestJson<WorktreeStatus>(`/api/tasks/${taskId}/worktree`),
    /** 合并任务分支；冲突/运行中/未启用返回 409。 */
    mergeWorktree: (taskId: number): Promise<{ merged: boolean }> =>
      requestJson<{ merged: boolean }>(`/api/tasks/${taskId}/worktree/merge`, {
        method: "POST",
      }),
    /** 清理任务 worktree 与分支；运行中返回 409。 */
    removeWorktree: (taskId: number): Promise<{ removed: boolean }> =>
      requestJson<{ removed: boolean }>(`/api/tasks/${taskId}/worktree`, {
        method: "DELETE",
      }),
    /** 任务已绑定的话题。 */
    subscriptions: (taskId: number): Promise<TaskSubscription[]> =>
      requestJson<TaskSubscription[]>(`/api/tasks/${taskId}/subscriptions`),
    /** 绑定任务到话题；重复绑定幂等。 */
    subscribeThread: (
      taskId: number,
      threadRootId: number,
    ): Promise<TaskSubscription> =>
      requestJson<TaskSubscription>(`/api/tasks/${taskId}/subscriptions`, {
        method: "POST",
        body: JSON.stringify({ threadRootId }),
      }),
    /** 解绑话题；返回是否确有绑定被删除。 */
    unsubscribeThread: (
      taskId: number,
      threadRootId: number,
    ): Promise<{ removed: boolean }> =>
      requestJson<{ removed: boolean }>(
        `/api/tasks/${taskId}/subscriptions/${threadRootId}`,
        { method: "DELETE" },
      ),
    /** 某话题已订阅的任务绑定。 */
    threadSubscriptions: (
      roomId: number,
      threadRootId: number,
    ): Promise<TaskSubscription[]> =>
      requestJson<TaskSubscription[]>(
        `/api/rooms/${roomId}/task-subscriptions?threadRootId=${threadRootId}`,
      ),
  },
  orchestration: {
    /** 读取房间级暂停状态；页面加载时用它水合，避免刷新后显示错误。 */
    getState: (roomId: number): Promise<OrchestrationPauseState> =>
      requestJson<OrchestrationPauseState>(
        `/api/rooms/${roomId}/orchestration`,
      ),
    pause: (roomId: number): Promise<OrchestrationPauseState> =>
      requestJson<OrchestrationPauseState>(
        `/api/rooms/${roomId}/orchestration/pause`,
        { method: "POST" },
      ),
    resume: (roomId: number): Promise<OrchestrationPauseState> =>
      requestJson<OrchestrationPauseState>(
        `/api/rooms/${roomId}/orchestration/resume`,
        { method: "POST" },
      ),
  },
};

/** 页面展示用：统一把未知异常转成可读文案。 */
export function errorMessage(error: unknown): string {
  if (error instanceof ApiError) {
    return error.message;
  }
  if (error instanceof Error) {
    return error.message;
  }
  return "未知错误";
}
