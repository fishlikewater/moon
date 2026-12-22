import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { Link, useLocation } from "react-router-dom";
import type {
  ApiProvider,
  HarnessBinariesResponse,
  RoomPermissionMode,
} from "@moon/shared";
import { api, errorMessage } from "../api/client";
import { BinaryStatusRow } from "../components/BinaryStatusRow";
import { formatFileSize } from "../components/attachmentView";
import { ListSkeleton } from "../components/layout/ListSkeleton";
import { PageHeader } from "../components/layout/PageHeader";
import RemoteAccessPanel from "../components/RemoteAccessPanel";
import UpdatePanel from "../components/UpdatePanel";
import {
  parseSettingsDraft,
  settingsToDraft,
  SETTINGS_LIMITS,
  type SettingsDraft,
  type SettingsDraftErrors,
} from "../settingsView";
import {
  CONTEXT_BUDGET_PRESETS,
  formatCompactNumber,
  formatExactCapacity,
  matchingPreset,
  parseCapacity,
} from "../capacityUnits";
import {
  SETTINGS_SECTIONS,
  searchSettings,
  type SettingsSearchHit,
  type SettingsSectionId,
} from "../settingsCatalog";
import { sectionForDraftKey, settingsSaveDelay } from "../settingsAutoSave";
import {
  locale,
  setLocale,
  t,
  type Locale,
} from "../i18n";
import {
  currentPreference,
  THEME_CHANGE_EVENT,
  writeThemePreference,
  type ThemePreference,
} from "../useTheme";
import { useContentWidth } from "../useContentWidth";
import { SETTINGS_CHANGED_EVENT } from "../useNotifications";

const PERMISSION_OPTIONS: ReadonlyArray<{
  value: RoomPermissionMode;
  label: string;
}> = [
  { value: "plan", label: "计划模式" },
  { value: "auto", label: "自主模式" },
  { value: "full", label: "完全访问" },
];

const THEME_OPTIONS: ReadonlyArray<{ value: ThemePreference; label: string }> = [
  { value: "light", label: "亮色" },
  { value: "dark", label: "暗色" },
  { value: "midnight", label: "午夜蓝" },
  { value: "system", label: "跟随系统" },
];

const LANGUAGE_OPTIONS: ReadonlyArray<{ value: Locale; label: string }> = [
  { value: "zh", label: "中文" },
  { value: "en", label: "English" },
];

/** 搜索命中高亮的保留时长；与 CSS 动画时长保持一致。 */
const HIGHLIGHT_MS = 1_600;

/** 设置页：左侧分区导航、服务端默认值、上下文/附件上限与本地主题偏好。 */
export default function SettingsPage() {
  const [draft, setDraft] = useState<SettingsDraft | null>(null);
  const [errors, setErrors] = useState<SettingsDraftErrors>({});
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  /** 最近一次保存成功的时间戳；只用于刷新远程访问状态。 */
  const [savedAt, setSavedAt] = useState<number | null>(null);
  /** 当前保存/已保存的分区；保存中与成功共用，1.5s 后清除。 */
  const [saveState, setSaveState] = useState<{
    section: SettingsSectionId;
    status: "saving" | "saved";
  } | null>(null);
  const [themePreference, setThemePreference] =
    useState<ThemePreference>(currentPreference);
  const contentWidth = useContentWidth();
  const [binaries, setBinaries] = useState<HarnessBinariesResponse | null>(null);
  const [binaryLoading, setBinaryLoading] = useState(false);
  const [binaryError, setBinaryError] = useState<string | null>(null);
  const [providers, setProviders] = useState<ApiProvider[] | null>(null);
  const [providersError, setProvidersError] = useState<string | null>(null);
  const [activeSection, setActiveSection] =
    useState<SettingsSectionId>("general");
  const [query, setQuery] = useState("");
  const highlightTimerRef = useRef<number | null>(null);
  const highlightedRef = useRef<HTMLElement | null>(null);
  const draftRef = useRef<SettingsDraft | null>(null);
  const versionRef = useRef(0);
  const lastKeyRef = useRef<keyof SettingsDraft>("defaultRoomPermissionMode");
  const saveTimerRef = useRef<number | null>(null);
  const savingRef = useRef(false);
  const pendingRef = useRef(false);

  const loadProviders = useCallback(async () => {
    try {
      setProviders(await api.apiProviders.list());
      setProvidersError(null);
    } catch (cause) {
      setProvidersError(errorMessage(cause));
    }
  }, []);

  const loadBinaries = useCallback(async () => {
    setBinaryLoading(true);
    setBinaryError(null);
    try {
      setBinaries(await api.harnesses.binaries());
    } catch (cause) {
      setBinaryError(errorMessage(cause));
    } finally {
      setBinaryLoading(false);
    }
  }, []);

  const load = useCallback(async () => {
    setLoading(true);
    setLoadError(null);
    try {
      const response = await api.settings.get();
      const next = settingsToDraft(response.settings);
      draftRef.current = next;
      setDraft(next);
    } catch (cause) {
      setLoadError(errorMessage(cause));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
    void loadBinaries();
    void loadProviders();
  }, [load, loadBinaries, loadProviders]);

  // 「已保存」短暂显示；连续保存会重置计时。
  useEffect(() => {
    if (saveState?.status !== "saved") {
      return;
    }
    const timer = window.setTimeout(() => setSaveState(null), 1_500);
    return () => window.clearTimeout(timer);
  }, [saveState]);

  // 页头主题按钮与设置页按钮共用同一偏好；任一入口切换后同步高亮。
  useEffect(() => {
    if (typeof window === "undefined") {
      return;
    }
    const sync = (event: Event) =>
      setThemePreference((event as CustomEvent<ThemePreference>).detail ?? currentPreference());
    window.addEventListener(THEME_CHANGE_EVENT, sync);
    return () => window.removeEventListener(THEME_CHANGE_EVENT, sync);
  }, []);

  // 从更新横幅跳转过来时，设置内容渲染后只滚动一次；编辑设置不重复触发。
  const location = useLocation();
  const scrolledHashRef = useRef<string | null>(null);
  useEffect(() => {
    if (loading || draft === null || typeof window === "undefined") {
      return;
    }
    if (location.hash !== "#settings-update") {
      scrolledHashRef.current = null;
      return;
    }
    if (scrolledHashRef.current === location.hash) {
      return;
    }
    const target = document.getElementById("settings-update");
    if (target === null) {
      return;
    }
    scrolledHashRef.current = location.hash;
    target.scrollIntoView({ behavior: "smooth", block: "start" });
  }, [loading, draft, location.hash]);

  // 分区跳转/搜索高亮/自动保存共用清理；卸载时移除残留高亮与计时器。
  useEffect(
    () => () => {
      if (highlightTimerRef.current !== null) {
        window.clearTimeout(highlightTimerRef.current);
      }
      if (saveTimerRef.current !== null) {
        window.clearTimeout(saveTimerRef.current);
      }
      highlightedRef.current?.classList.remove("is-highlight");
    },
    [],
  );

  const scheduleAutoSave = (key: keyof SettingsDraft) => {
    lastKeyRef.current = key;
    if (saveTimerRef.current !== null) {
      window.clearTimeout(saveTimerRef.current);
    }
    saveTimerRef.current = window.setTimeout(() => {
      saveTimerRef.current = null;
      void persist();
    }, settingsSaveDelay(key));
  };

  const persist = async () => {
    const current = draftRef.current;
    if (current === null) {
      return;
    }
    if (savingRef.current) {
      pendingRef.current = true;
      return;
    }
    const parsed = parseSettingsDraft(current);
    if (!parsed.ok) {
      setErrors(parsed.errors);
      setSaveState(null);
      return;
    }
    setErrors({});
    const version = versionRef.current;
    const section = sectionForDraftKey(lastKeyRef.current);
    savingRef.current = true;
    setSaving(true);
    setSaveError(null);
    setSaveState({ section, status: "saving" });
    try {
      const updated = await api.settings.update(parsed.settings);
      if (version === versionRef.current) {
        const next = settingsToDraft(updated);
        draftRef.current = next;
        setDraft(next);
      }
      if (
        lastKeyRef.current === "remoteAccessEnabled" ||
        lastKeyRef.current === "remoteAccessPort"
      ) {
        setSavedAt(Date.now());
      }
      setSaveState({ section, status: "saved" });
      window.dispatchEvent(new Event(SETTINGS_CHANGED_EVENT));
      void loadBinaries();
    } catch (cause) {
      setSaveError(errorMessage(cause));
      setSaveState(null);
    } finally {
      savingRef.current = false;
      setSaving(false);
      if (pendingRef.current) {
        pendingRef.current = false;
        void persist();
      }
    }
  };

  const update = <K extends keyof SettingsDraft>(
    key: K,
    value: SettingsDraft[K],
  ) => {
    const current = draftRef.current;
    if (current === null) {
      return;
    }
    const next = { ...current, [key]: value };
    draftRef.current = next;
    versionRef.current += 1;
    setDraft(next);
    setSaveError(null);
    scheduleAutoSave(key);
  };

  const chooseTheme = (preference: ThemePreference) => {
    writeThemePreference(preference);
    setThemePreference(preference);
  };

  /** 换供应商时清空模型选择，避免保留不属于新供应商的模型 id。 */
  const chooseSuggestionProvider = (value: string) => {
    const current = draftRef.current;
    if (current === null) {
      return;
    }
    const next = {
      ...current,
      suggestNextPromptProviderId: value,
      suggestNextPromptModelId: "",
    };
    draftRef.current = next;
    versionRef.current += 1;
    setDraft(next);
    setSaveError(null);
    scheduleAutoSave("suggestNextPromptProviderId");
  };

  const jumpToSection = (section: SettingsSectionId) => {
    setActiveSection(section);
    setQuery("");
    document
      .getElementById(`settings-section-${section}`)
      ?.scrollIntoView({ behavior: "smooth", block: "start" });
  };

  const highlight = (element: HTMLElement) => {
    if (highlightTimerRef.current !== null) {
      window.clearTimeout(highlightTimerRef.current);
    }
    highlightedRef.current?.classList.remove("is-highlight");
    highlightedRef.current = element;
    element.classList.add("is-highlight");
    element.scrollIntoView({ behavior: "smooth", block: "center" });
    highlightTimerRef.current = window.setTimeout(() => {
      element.classList.remove("is-highlight");
      highlightedRef.current = null;
      highlightTimerRef.current = null;
    }, HIGHLIGHT_MS);
  };

  const jumpToHit = (hit: SettingsSearchHit) => {
    setActiveSection(hit.sectionId);
    setQuery("");
    const sectionElement = document.getElementById(
      `settings-section-${hit.sectionId}`,
    );
    if (hit.kind === "section") {
      if (sectionElement !== null) {
        highlight(sectionElement);
      }
      return;
    }
    const fieldElement = hit.domId
      ? document.getElementById(hit.domId)
      : document.querySelector<HTMLElement>(
          `[data-settings-field="${hit.fieldId}"]`,
        );
    // 目录字段若缺定位点，退回高亮整个分区，避免点击结果毫无反馈。
    const target = fieldElement ?? sectionElement;
    if (target !== null) {
      highlight(target);
    }
  };

  const saveStateBadge = (section: SettingsSectionId) =>
    saveState?.section === section ? (
      <p className={`settings-save-state is-${saveState.status}`} role="status">
        {saveState.status === "saving" ? "保存中…" : "已保存"}
      </p>
    ) : null;

  // 「建议下一提示」下拉的派生状态：只有供应商列表加载成功后才能判断
  // 已保存值是否失效；加载中或加载失败时不误报「已删除」。
  const providersReady = providers !== null && providersError === null;
  const allProviders = providers ?? [];
  const selectedSuggestionProviderId = draft?.suggestNextPromptProviderId ?? "0";
  const savedProvider = allProviders.find(
    (provider) => String(provider.id) === selectedSuggestionProviderId,
  );
  const suggestionProviderOptions = allProviders.filter(
    (provider) => provider.enabled,
  );
  const savedProviderNotice =
    !providersReady || selectedSuggestionProviderId === "0"
      ? null
      : savedProvider === undefined
        ? `供应商 #${selectedSuggestionProviderId} 已删除，请重新选择`
        : !savedProvider.enabled
          ? `供应商「${savedProvider.name}」已停用，请重新选择`
          : null;
  const suggestionModels = savedProvider?.models ?? [];
  const selectedSuggestionModelId = draft?.suggestNextPromptModelId ?? "";
  const savedModelMissing =
    providersReady &&
    selectedSuggestionModelId !== "" &&
    !suggestionModels.some((model) => model.id === selectedSuggestionModelId);

  const searchHits = useMemo(() => searchSettings(query), [query]);
  const budgetChars =
    draft === null ? null : parseCapacity(draft.contextBudgetChars, "tokens");
  const budgetPreset =
    draft === null
      ? null
      : matchingPreset(
          draft.contextBudgetChars,
          CONTEXT_BUDGET_PRESETS,
          "tokens",
        );
  const attachmentBytes =
    draft === null
      ? null
      : parseCapacity(draft.attachmentMaxFileBytes, "bytes");

  return (
    <div className="page settings-page">
      <PageHeader
        title="设置"
        subtitle="应用级默认值保存在本机数据库；主题与侧栏状态只保存在当前浏览器。"
      />

      {loadError !== null && (
        <div className="settings-banner is-error" role="alert">
          <span>{loadError}</span>
          <button type="button" className="btn btn-secondary btn-sm" onClick={() => void load()}>
            重试
          </button>
        </div>
      )}

      {loading && draft === null ? (
        <ListSkeleton variant="room" count={4} />
      ) : draft === null ? null : (
        <div className="settings-layout">
          <nav className="settings-nav" aria-label="设置分区">
            {SETTINGS_SECTIONS.map((section) => (
              <button
                key={section.id}
                type="button"
                className="settings-nav-item"
                aria-current={
                  activeSection === section.id ? "true" : undefined
                }
                onClick={() => jumpToSection(section.id)}
              >
                {section.label}
              </button>
            ))}
          </nav>

          <div className="settings-content">
            <div className="settings-search" role="search">
              <input
                type="search"
                className="input settings-search-input"
                aria-label="搜索设置"
                placeholder="搜索设置，例如「端口」「主题」"
                value={query}
                onChange={(event) => setQuery(event.target.value)}
              />
              {query.trim() !== "" && (
                <div
                  className="settings-search-results"
                  role="region"
                  aria-label="设置搜索结果"
                >
                  {searchHits.length === 0 ? (
                    <p className="settings-search-empty">
                      没有找到匹配的设置
                    </p>
                  ) : (
                    <ul className="settings-search-list">
                      {searchHits.map((hit) => (
                        <li key={hit.key}>
                          <button
                            type="button"
                            className="settings-search-hit"
                            onClick={() => jumpToHit(hit)}
                          >
                            <span className="settings-search-hit-label">
                              {hit.label}
                            </span>
                            <span className="settings-search-hit-section">
                              {hit.sectionLabel}
                            </span>
                          </button>
                        </li>
                      ))}
                    </ul>
                  )}
                </div>
              )}
            </div>

            <form
              className="settings-form"
              onSubmit={(event) => event.preventDefault()}
              noValidate
            >
              {/* 字段错误统一由 parseSettingsDraft 呈现；禁用原生校验避免 min/max/step 气泡拦截提交。 */}
              <div
                className="settings-section"
                id="settings-section-general"
              >
                {saveStateBadge("general")}
                <section className="card settings-card" aria-labelledby="settings-room">
                  <h2 className="card-title" id="settings-room">
                    新建房间默认值
                  </h2>
                  <div className="form-grid">
                    <label className="field" data-settings-field="defaultRoomPermissionMode">
                      <span className="field-label">默认权限模式</span>
                      <select
                        value={draft.defaultRoomPermissionMode}
                        onChange={(event) =>
                          update(
                            "defaultRoomPermissionMode",
                            event.target.value as RoomPermissionMode,
                          )
                        }
                      >
                        {PERMISSION_OPTIONS.map((option) => (
                          <option key={option.value} value={option.value}>
                            {option.label}
                          </option>
                        ))}
                      </select>
                      <span className="field-hint">只影响新建房间，已有房间不改变。</span>
                    </label>
                    <label className="field" data-settings-field="defaultRoomDiscussionRounds">
                      <span className="field-label">默认讨论轮数</span>
                      <input
                        type="number"
                        min={SETTINGS_LIMITS.discussionRounds.min}
                        max={SETTINGS_LIMITS.discussionRounds.max}
                        value={draft.defaultRoomDiscussionRounds}
                        onChange={(event) =>
                          update("defaultRoomDiscussionRounds", event.target.value)
                        }
                        aria-invalid={errors.defaultRoomDiscussionRounds !== undefined}
                      />
                      {errors.defaultRoomDiscussionRounds !== undefined ? (
                        <span className="field-error">{errors.defaultRoomDiscussionRounds}</span>
                      ) : (
                        <span className="field-hint">
                          {SETTINGS_LIMITS.discussionRounds.min}–
                          {SETTINGS_LIMITS.discussionRounds.max} 轮。
                        </span>
                      )}
                    </label>
                  </div>
                </section>
              </div>

              <div
                className="settings-section"
                id="settings-section-appearance"
              >
                {saveStateBadge("appearance")}
                <section className="card settings-card" aria-labelledby="settings-appearance">
                  <h2 className="card-title" id="settings-appearance">
                    外观
                  </h2>
                  <p className="settings-note">主题保存在本机浏览器，不同设备互不影响。</p>
                  <div
                    className="theme-choices"
                    role="group"
                    aria-label="主题"
                    data-settings-field="theme"
                  >
                    {THEME_OPTIONS.map((option) => (
                      <button
                        key={option.value}
                        type="button"
                        className="theme-choice"
                        aria-label={option.label}
                        aria-pressed={themePreference === option.value}
                        onClick={() => chooseTheme(option.value)}
                      >
                        <span className={`theme-preview preview-${option.value}`} aria-hidden="true" />
                        <span className="theme-name">
                          {option.label}
                          {themePreference === option.value && <span aria-hidden="true">✓</span>}
                        </span>
                      </button>
                    ))}
                  </div>
                  <p className="settings-note">界面语言保存在本机浏览器，切换后页面会重新加载。</p>
                  <div
                    className="settings-segmented"
                    role="group"
                    aria-label="界面语言"
                    data-settings-field="language"
                  >
                    {LANGUAGE_OPTIONS.map((option) => (
                      <button
                        key={option.value}
                        type="button"
                        className="btn btn-secondary"
                        aria-pressed={locale() === option.value}
                        onClick={() => setLocale(option.value)}
                      >
                        {option.label}
                      </button>
                    ))}
                  </div>
                  <p className="settings-note">
                    内容宽度保存在本机浏览器；宽屏按比例展开，窄屏保持单列。
                  </p>
                  <div
                    className="settings-segmented"
                    role="group"
                    aria-label="内容宽度"
                    data-settings-field="contentWidth"
                  >
                    <button
                      type="button"
                      className="btn btn-secondary"
                      aria-pressed={contentWidth.preference.mode === "standard"}
                      onClick={() => contentWidth.setMode("standard")}
                    >
                      标准
                    </button>
                    <button
                      type="button"
                      className="btn btn-secondary"
                      aria-pressed={contentWidth.preference.mode === "wide"}
                      onClick={() => contentWidth.setMode("wide")}
                    >
                      宽屏
                    </button>
                  </div>
                  {contentWidth.preference.mode === "wide" ? (
                    <label className="settings-width">
                      <span>内容宽度比例</span>
                      <input
                        type="range"
                        min={50}
                        max={100}
                        step={5}
                        value={Math.round(contentWidth.preference.ratio * 100)}
                        aria-label="内容宽度比例"
                        onChange={(event) =>
                          contentWidth.setRatio(Number(event.target.value) / 100)
                        }
                      />
                      <span className="settings-width-value">
                        {Math.round(contentWidth.preference.ratio * 100)}%
                      </span>
                    </label>
                  ) : null}
                  <div>
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      onClick={contentWidth.reset}
                    >
                      恢复标准列
                    </button>
                  </div>
                </section>
              </div>

              <div
                className="settings-section"
                id="settings-section-models"
              >
                {saveStateBadge("models")}
                <section className="card settings-card" aria-labelledby="settings-models">
                  <h2 className="card-title" id="settings-models">
                    模型
                  </h2>
                  <p className="settings-note">
                    供应商、密钥与模型能力在模型页管理；这里只设置建议下一提示使用的默认模型。
                  </p>
                  <div>
                    <Link className="btn btn-secondary btn-sm" to="/models">
                      管理模型供应商
                    </Link>
                  </div>
                </section>

                <section className="card settings-card" aria-labelledby="settings-suggestions">
                  <h2 className="card-title" id="settings-suggestions">
                    建议下一提示
                  </h2>
                  <p className="settings-note">
                    常规聊天成功结束后，用所选模型生成一条简短的下一句提示，显示在输入框上方；
                    点击即可填入。默认关闭，生成失败只会静默跳过。
                  </p>
                  <label
                    className="field field-checkbox"
                    data-settings-field="suggestNextPromptEnabled"
                  >
                    <input
                      type="checkbox"
                      checked={draft.suggestNextPromptEnabled}
                      onChange={(event) =>
                        update("suggestNextPromptEnabled", event.target.checked)
                      }
                    />
                    <span>启用建议下一提示</span>
                  </label>
                  {providersError !== null && (
                    <p className="field-error" role="alert">
                      {providersError}
                    </p>
                  )}
                  <div className="form-grid">
                    <label
                      className="field"
                      data-settings-field="suggestNextPromptProviderId"
                    >
                      <span className="field-label">供应商</span>
                      <select
                        value={draft.suggestNextPromptProviderId}
                        onChange={(event) =>
                          chooseSuggestionProvider(event.target.value)
                        }
                        aria-invalid={
                          errors.suggestNextPromptProviderId !== undefined
                        }
                      >
                        <option value="0">未选择</option>
                        {suggestionProviderOptions.map((provider) => (
                          <option key={provider.id} value={String(provider.id)}>
                            {provider.name}
                          </option>
                        ))}
                        {providersReady &&
                          selectedSuggestionProviderId !== "0" &&
                          savedProvider === undefined && (
                            <option value={selectedSuggestionProviderId}>
                              已删除的供应商 #{selectedSuggestionProviderId}
                            </option>
                          )}
                        {savedProvider !== undefined &&
                          !savedProvider.enabled &&
                          selectedSuggestionProviderId !== "0" && (
                            <option value={selectedSuggestionProviderId}>
                              已停用的供应商：{savedProvider.name}
                            </option>
                          )}
                      </select>
                      {errors.suggestNextPromptProviderId !== undefined ? (
                        <span className="field-error">
                          {errors.suggestNextPromptProviderId}
                        </span>
                      ) : savedProviderNotice !== null ? (
                        <span className="field-error">{savedProviderNotice}</span>
                      ) : (
                        <span className="field-hint">
                          只列出已启用的模型供应商；在「模型」页管理。
                        </span>
                      )}
                    </label>
                    <label
                      className="field"
                      data-settings-field="suggestNextPromptModelId"
                    >
                      <span className="field-label">模型</span>
                      <select
                        value={draft.suggestNextPromptModelId}
                        onChange={(event) =>
                          update("suggestNextPromptModelId", event.target.value)
                        }
                        disabled={selectedSuggestionProviderId === "0"}
                        aria-invalid={errors.suggestNextPromptModelId !== undefined}
                      >
                        <option value="">未选择</option>
                        {suggestionModels.map((model) => (
                          <option key={model.id} value={model.id}>
                            {model.name}
                          </option>
                        ))}
                        {savedModelMissing && (
                          <option value={selectedSuggestionModelId}>
                            已删除的模型：{selectedSuggestionModelId}
                          </option>
                        )}
                      </select>
                      {errors.suggestNextPromptModelId !== undefined ? (
                        <span className="field-error">
                          {errors.suggestNextPromptModelId}
                        </span>
                      ) : (
                        <span className="field-hint">
                          建议使用便宜、响应快的文本模型。
                        </span>
                      )}
                    </label>
                  </div>
                </section>
              </div>

              <div
                className="settings-section"
                id="settings-section-agents"
              >
                {saveStateBadge("agents")}
                <section className="card settings-card" aria-labelledby="settings-harness-binaries">
                  <h2 className="card-title" id="settings-harness-binaries">
                    Harness 可执行文件
                  </h2>
                  <p className="settings-note">
                    {t("zcode 与 Codex 留空时按系统位置自动检测；Moder Core 随 Moon 安装包提供（Windows x64、Linux x64、macOS arm64），也可通过 MOON_MODER_BIN 覆盖。保存后自动刷新检测结果。")}
                  </p>
                  <div className="form-grid">
                    <label className="field" data-settings-field="zcodeBinPath">
                      <span className="field-label">zcode 路径</span>
                      <input
                        type="text"
                        value={draft.zcodeBinPath}
                        placeholder="留空自动检测，可填 ZCode 可执行文件或 zcode.cjs"
                        spellCheck={false}
                        autoComplete="off"
                        onChange={(event) => update("zcodeBinPath", event.target.value)}
                        aria-invalid={errors.zcodeBinPath !== undefined}
                      />
                      {errors.zcodeBinPath !== undefined ? (
                        <span className="field-error">{errors.zcodeBinPath}</span>
                      ) : (
                        <span className="field-hint">
                          Windows 指向 ZCode.exe 或 resources/glm/zcode.cjs；macOS 指向 ZCode.app 或 Contents/Resources/glm/zcode.cjs。
                        </span>
                      )}
                    </label>
                    <label className="field" data-settings-field="codexBinPath">
                      <span className="field-label">codex 路径</span>
                      <input
                        type="text"
                        value={draft.codexBinPath}
                        placeholder="留空自动检测，可填 codex 可执行文件"
                        spellCheck={false}
                        autoComplete="off"
                        onChange={(event) => update("codexBinPath", event.target.value)}
                        aria-invalid={errors.codexBinPath !== undefined}
                      />
                      {errors.codexBinPath !== undefined ? (
                        <span className="field-error">{errors.codexBinPath}</span>
                      ) : (
                        <span className="field-hint">指向 codex 可执行文件。</span>
                      )}
                    </label>
                  </div>
                  <div className="settings-binary-list" data-settings-field="binaryRefresh">
                    <BinaryStatusRow name="zcode" status={binaries?.zcode} />
                    <BinaryStatusRow name="codex" status={binaries?.codex} />
                    <BinaryStatusRow name="Moder Core" status={binaries?.moder} />
                  </div>
                  <div className="settings-binary-actions">
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      disabled={binaryLoading}
                      onClick={() => void loadBinaries()}
                    >
                      {binaryLoading ? "检测中…" : "刷新检测"}
                    </button>
                    {binaryError !== null && (
                      <span className="field-error" role="alert">
                        {binaryError}
                      </span>
                    )}
                  </div>
                </section>
              </div>

              <div
                className="settings-section"
                id="settings-section-orchestration"
              >
                {saveStateBadge("orchestration")}
                <section
                  className="card settings-card"
                  aria-labelledby="settings-orchestration"
                >
                  <h2 className="card-title" id="settings-orchestration">
                    编排
                  </h2>
                  <p className="settings-note">
                    服务重启后，被中断的编排任务会先写入恢复注记再自动续跑；关闭后任务保持阻塞，由你手动启动。
                  </p>
                  <label
                    className="field field-checkbox"
                    data-settings-field="autoResumeTasks"
                  >
                    <input
                      type="checkbox"
                      checked={draft.autoResumeTasks}
                      onChange={(event) =>
                        update("autoResumeTasks", event.target.checked)
                      }
                    />
                    <span>自动续跑被中断的任务</span>
                  </label>
                </section>
              </div>

              <div
                className="settings-section"
                id="settings-section-notifications"
              >
                {saveStateBadge("notifications")}
                <section className="card settings-card" aria-labelledby="settings-notifications">
                  <h2 className="card-title" id="settings-notifications">
                    通知
                  </h2>
                  <p className="settings-note">
                    运行结束、失败或需要你处理时提示；桌面端可同时发送系统通知。关闭后只影响提示，不影响收件箱与房间状态。
                  </p>
                  <label
                    className="field field-checkbox"
                    data-settings-field="notifyRunFinished"
                  >
                    <input
                      type="checkbox"
                      checked={draft.notifyRunFinished}
                      onChange={(event) =>
                        update("notifyRunFinished", event.target.checked)
                      }
                    />
                    <span>运行成功结束</span>
                  </label>
                  <label
                    className="field field-checkbox"
                    data-settings-field="notifyRunFailed"
                  >
                    <input
                      type="checkbox"
                      checked={draft.notifyRunFailed}
                      onChange={(event) =>
                        update("notifyRunFailed", event.target.checked)
                      }
                    />
                    <span>运行失败</span>
                  </label>
                  <label
                    className="field field-checkbox"
                    data-settings-field="notifyNeedsYou"
                  >
                    <input
                      type="checkbox"
                      checked={draft.notifyNeedsYou}
                      onChange={(event) =>
                        update("notifyNeedsYou", event.target.checked)
                      }
                    />
                    <span>需要你</span>
                  </label>
                  <label
                    className="field field-checkbox"
                    data-settings-field="notifyDesktopEnabled"
                  >
                    <input
                      type="checkbox"
                      checked={draft.notifyDesktopEnabled}
                      onChange={(event) =>
                        update("notifyDesktopEnabled", event.target.checked)
                      }
                    />
                    <span>桌面系统通知</span>
                  </label>
                </section>
              </div>

              <div
                className="settings-section"
                id="settings-section-data"
              >
                {saveStateBadge("data")}
                <section className="card settings-card" aria-labelledby="settings-context">
                  <h2 className="card-title" id="settings-context">
                    上下文
                  </h2>
                  <label
                    className="settings-check"
                    data-settings-field="contextCompressionEnabled"
                  >
                    <input
                      type="checkbox"
                      checked={draft.contextCompressionEnabled}
                      onChange={(event) =>
                        update("contextCompressionEnabled", event.target.checked)
                      }
                    />
                    <span>长对话自动压缩：保留最近消息全文，较早内容压成摘要。</span>
                  </label>
                  <div className="form-grid">
                    <div className="field" data-settings-field="contextBudgetChars">
                      <label className="field-label" htmlFor="settings-context-budget">
                        上下文字符预算
                      </label>
                      <div className="capacity-controls">
                        <input
                          id="settings-context-budget"
                          type="text"
                          placeholder="24K 或 1M"
                          spellCheck={false}
                          autoComplete="off"
                          value={draft.contextBudgetChars}
                          onChange={(event) =>
                            update("contextBudgetChars", event.target.value)
                          }
                          aria-invalid={errors.contextBudgetChars !== undefined}
                          disabled={!draft.contextCompressionEnabled}
                        />
                        <select
                          value={budgetPreset === null ? "" : String(budgetPreset)}
                          onChange={(event) => {
                            const next = Number(event.target.value);
                            if (Number.isSafeInteger(next) && next > 0) {
                              update(
                                "contextBudgetChars",
                                formatExactCapacity(next, "tokens"),
                              );
                            }
                          }}
                          aria-label="上下文预算预设"
                          disabled={!draft.contextCompressionEnabled}
                        >
                          <option value="">自定义</option>
                          {CONTEXT_BUDGET_PRESETS.map((preset) => (
                            <option key={preset} value={preset}>
                              {formatExactCapacity(preset, "tokens")}
                            </option>
                          ))}
                        </select>
                      </div>
                      {errors.contextBudgetChars !== undefined ? (
                        <span className="field-error">{errors.contextBudgetChars}</span>
                      ) : (
                        <span className="field-hint">
                          {`${formatExactCapacity(SETTINGS_LIMITS.contextBudgetChars.min, "tokens")}–${formatExactCapacity(SETTINGS_LIMITS.contextBudgetChars.max, "tokens")} 字符；支持整数或 K/M（1K = 1,000 字符，1M = 1,000,000 字符），也可选择常用预设。`}
                          {budgetChars !== null &&
                            `当前约 ${formatCompactNumber(Math.ceil(budgetChars / 4))} tokens（按 4 字符约 1 token 估算，仅供展示）。`}
                        </span>
                      )}
                    </div>
                  </div>
                </section>

                <section className="card settings-card" aria-labelledby="settings-attachments">
                  <h2 className="card-title" id="settings-attachments">
                    附件
                  </h2>
                  <div className="form-grid">
                    <div className="field" data-settings-field="attachmentMaxFileBytes">
                      <label
                        className="field-label"
                        htmlFor="settings-attachment-max-file"
                      >
                        单个附件上限
                      </label>
                      <input
                        id="settings-attachment-max-file"
                        type="text"
                        placeholder="25M"
                        spellCheck={false}
                        autoComplete="off"
                        value={draft.attachmentMaxFileBytes}
                        onChange={(event) =>
                          update("attachmentMaxFileBytes", event.target.value)
                        }
                        aria-invalid={errors.attachmentMaxFileBytes !== undefined}
                      />
                      {errors.attachmentMaxFileBytes !== undefined ? (
                        <span className="field-error">{errors.attachmentMaxFileBytes}</span>
                      ) : (
                        <span className="field-hint">
                          {`支持整数或 K/M（按 1K = 1,024 字节、1M = 1,048,576 字节换算）。`}
                          {attachmentBytes !== null &&
                            `当前 ${formatFileSize(attachmentBytes)}（${attachmentBytes.toLocaleString("en-US")} 字节）。`}
                        </span>
                      )}
                    </div>
                    <label
                      className="field"
                      data-settings-field="attachmentMaxFilesPerMessage"
                    >
                      <span className="field-label">单条消息附件数</span>
                      <input
                        type="number"
                        min={SETTINGS_LIMITS.attachmentMaxFilesPerMessage.min}
                        max={SETTINGS_LIMITS.attachmentMaxFilesPerMessage.max}
                        value={draft.attachmentMaxFilesPerMessage}
                        onChange={(event) =>
                          update("attachmentMaxFilesPerMessage", event.target.value)
                        }
                        aria-invalid={
                          errors.attachmentMaxFilesPerMessage !== undefined
                        }
                      />
                      {errors.attachmentMaxFilesPerMessage !== undefined ? (
                        <span className="field-error">
                          {errors.attachmentMaxFilesPerMessage}
                        </span>
                      ) : (
                        <span className="field-hint">
                          {SETTINGS_LIMITS.attachmentMaxFilesPerMessage.min}–
                          {SETTINGS_LIMITS.attachmentMaxFilesPerMessage.max} 个。
                        </span>
                      )}
                    </label>
                  </div>
                </section>

                <section className="card settings-card" aria-labelledby="settings-runtime">
                  <h2 className="card-title" id="settings-runtime">
                    运行信息
                  </h2>
                  <div className="form-grid">
                    <label className="field" data-settings-field="runTimeoutSecs">
                      <span className="field-label">运行总时长上限（秒）</span>
                      <input
                        type="number"
                        min={0}
                        max={SETTINGS_LIMITS.runTimeoutSecs.max}
                        step={60}
                        value={draft.runTimeoutSecs}
                        onChange={(event) => update("runTimeoutSecs", event.target.value)}
                        aria-invalid={errors.runTimeoutSecs !== undefined}
                      />
                      {errors.runTimeoutSecs !== undefined ? (
                        <span className="field-error">{errors.runTimeoutSecs}</span>
                      ) : (
                        <span className="field-hint">
                          {SETTINGS_LIMITS.runTimeoutSecs.min}–
                          {SETTINGS_LIMITS.runTimeoutSecs.max} 秒；0 表示不限制。单次
                          harness 运行超过该时长会被终止。
                        </span>
                      )}
                    </label>
                    <div className="field">
                      <span className="field-label">数据保存</span>
                      <span className="field-hint">
                        本机数据库（不含云端同步）
                      </span>
                    </div>
                  </div>
                </section>

                <RemoteAccessPanel
                  enabled={draft.remoteAccessEnabled}
                  port={draft.remoteAccessPort}
                  portError={errors.remoteAccessPort}
                  disabled={saving}
                  refreshKey={savedAt}
                  onEnabledChange={(value) => update("remoteAccessEnabled", value)}
                  onPortChange={(value) => update("remoteAccessPort", value)}
                />
              </div>

              <div
                className="settings-section"
                id="settings-section-shortcuts"
              >
                {saveStateBadge("shortcuts")}
                <section className="card settings-card" aria-labelledby="settings-shortcuts">
                  <h2 className="card-title" id="settings-shortcuts">
                    快捷键
                  </h2>
                  <p className="settings-note">
                    以下快捷键在应用内全局或对应输入框生效；输入法组合中的 Enter 只确认候选，不发送消息。
                  </p>
                  <dl className="settings-shortcuts">
                    <div data-settings-field="commandPalette">
                      <dt>打开命令面板</dt>
                      <dd>
                        <kbd>Ctrl</kbd> / <kbd>⌘</kbd> + <kbd>K</kbd>
                      </dd>
                    </div>
                    <div data-settings-field="closeOverlay">
                      <dt>关闭弹层或取消</dt>
                      <dd>
                        <kbd>Esc</kbd>
                      </dd>
                    </div>
                    <div data-settings-field="sendMessage">
                      <dt>发送消息</dt>
                      <dd>
                        <kbd>Enter</kbd>
                      </dd>
                    </div>
                    <div data-settings-field="newline">
                      <dt>输入换行</dt>
                      <dd>
                        <kbd>Shift</kbd> + <kbd>Enter</kbd>
                      </dd>
                    </div>
                  </dl>
                </section>
              </div>

              <div
                className="settings-section"
                id="settings-section-about"
              >
                {saveStateBadge("about")}
                <UpdatePanel />
                <div className="form-actions">
                  <Link className="btn btn-secondary btn-sm" to="/diagnostics">
                    打开诊断页
                  </Link>
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    disabled={saving}
                    onClick={() => void load()}
                  >
                    重新加载
                  </button>
                </div>
              </div>

              {saveError !== null && (
                <div className="settings-banner is-error" role="alert">
                  {saveError}
                </div>
              )}

            </form>
          </div>
        </div>
      )}
    </div>
  );
}
