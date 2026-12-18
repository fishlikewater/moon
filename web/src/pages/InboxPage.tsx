import { useCallback, useEffect, useRef, useState } from "react";
import type {
  InboxItem,
  InboxResponse,
  InboxSection as InboxSectionKind,
  SnoozeUntil,
} from "@moon/shared";
import { api, errorMessage } from "../api/client";
import { InboxRow } from "../components/InboxRow";
import { InboxSection } from "../components/InboxSection";
import { PageHeader } from "../components/layout/PageHeader";
import { ListSkeleton } from "../components/layout/ListSkeleton";
import { deviceScope } from "../runtime";

const SECTION_DEFS: ReadonlyArray<{
  key: InboxSectionKind;
  title: string;
  empty: string;
}> = [
  { key: "needs_you", title: "需要你", empty: "现在没有需要你处理的事项" },
  { key: "running", title: "进行中", empty: "没有进行中的运行" },
  { key: "snoozed", title: "稍后处理", empty: "没有稍后处理的项" },
  { key: "done", title: "已处理", empty: "还没有已处理记录" },
];

/** 轮询间隔与侧栏一致，避免同一页面出现两种刷新节奏。 */
const REFRESH_INTERVAL_MS = 30_000;

/**
 * 收件箱页：服务端已按分区排序，这里只负责展示、折叠与动作。
 *
 * 操作成功后重新拉取；失败保留上一次列表并显示错误。
 */
export default function InboxPage() {
  const [data, setData] = useState<InboxResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const [expanded, setExpanded] = useState<Record<InboxSectionKind, boolean>>({
    needs_you: true,
    running: true,
    snoozed: false,
    done: false,
  });
  const mountedRef = useRef(true);
  const latestLoad = useRef(0);
  const readOnly = deviceScope() === "read_only";

  const load = useCallback(async () => {
    const request = ++latestLoad.current;
    try {
      const next = await api.inbox.list();
      if (!mountedRef.current || request !== latestLoad.current) {
        return;
      }
      setData(next);
      setError(null);
    } catch (cause) {
      if (mountedRef.current && request === latestLoad.current) {
        setError(errorMessage(cause));
      }
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    void load();
    const timer = window.setInterval(() => {
      setNow(Date.now());
      void load();
    }, REFRESH_INTERVAL_MS);
    return () => {
      mountedRef.current = false;
      window.clearInterval(timer);
    };
  }, [load]);

  const perform = useCallback(
    async (key: string, action: () => Promise<unknown>) => {
      setBusyKey(key);
      try {
        await action();
        await load();
      } catch (cause) {
        setError(errorMessage(cause));
      } finally {
        if (mountedRef.current) {
          setBusyKey(null);
        }
      }
    },
    [load],
  );

  const markDone = (item: InboxItem) => {
    void perform(item.key, () => api.inbox.done(item.key));
  };
  const snooze = (item: InboxItem, until: SnoozeUntil) => {
    void perform(item.key, () => api.inbox.snooze(item.key, until));
  };
  const retry = (item: InboxItem) => {
    const interactionId = item.interactionId;
    if (interactionId === null) {
      return;
    }
    void perform(item.key, () =>
      api.rooms.retryInteraction(item.roomId, interactionId),
    );
  };
  const abandon = (item: InboxItem) => {
    const interactionId = item.interactionId;
    if (interactionId === null) {
      return;
    }
    void perform(item.key, () =>
      api.rooms.abandonInteraction(item.roomId, interactionId),
    );
  };
  const decideCandidate = (
    item: InboxItem,
    action: "accept" | "ignore",
  ) => {
    const candidateId = item.candidateId;
    if (candidateId === undefined) {
      return;
    }
    void perform(item.key, () =>
      api.inbox.decideCandidate(candidateId, action),
    );
  };

  const toggle = (section: InboxSectionKind) => {
    setExpanded((current) => ({
      ...current,
      [section]: !current[section],
    }));
  };

  return (
    <section className="page">
      <PageHeader
        title="收件箱"
        subtitle="按「现在该谁动」汇总跨房间待办；完成与稍后只影响收件箱显示。"
        actions={
          <div className="page-stat">
            <span className="page-stat-value">
              {data === null ? "—" : data.counts.needsYou}
            </span>
            <span className="page-stat-label">需要你</span>
          </div>
        }
      />

      {error !== null && (
        <p className="inbox-error" role="alert">
          <span>{error}</span>
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => void load()}>
            重新加载
          </button>
        </p>
      )}

      {readOnly && (
        <p className="banner banner-info" role="status">
          此设备为只读权限：完成、稍后、重试、放弃与候选决策不可用。
        </p>
      )}

      {data === null ? (
        error === null ? <ListSkeleton variant="inbox" /> : null
      ) : (
        <div className="inbox-sections">
          {SECTION_DEFS.map((section) => {
            const items = data.items.filter(
              (item) => item.section === section.key,
            );
            return (
              <InboxSection
                key={section.key}
                title={section.title}
                count={items.length}
                expanded={expanded[section.key]}
                empty={section.empty}
                onToggle={() => toggle(section.key)}
              >
                {items.map((item) => (
                  <InboxRow
                    key={item.key}
                    item={item}
                    now={now}
                    busy={busyKey === item.key}
                    readOnly={readOnly}
                    onDone={markDone}
                    onSnooze={snooze}
                    onRetry={retry}
                    onAbandon={abandon}
                    onDecideCandidate={decideCandidate}
                  />
                ))}
              </InboxSection>
            );
          })}
        </div>
      )}
    </section>
  );
}
