import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import type {
  ModelPrice,
  UsageDay,
  UsageGroup,
  UsageSummary,
} from "@moon/shared";
import { api, errorMessage } from "../api/client";
import { formatCompactNumber } from "../capacityUnits";
import { EmptyState } from "../components/layout/EmptyState";
import { ListSkeleton } from "../components/layout/ListSkeleton";
import { PageHeader } from "../components/layout/PageHeader";

export type UsageRange = 7 | 30 | 90 | 0;

const RANGE_OPTIONS: ReadonlyArray<{ value: UsageRange; label: string }> = [
  { value: 7, label: "7 天" },
  { value: 30, label: "30 天" },
  { value: 90, label: "90 天" },
  { value: 0, label: "全部" },
];

const DAY_MS = 24 * 60 * 60 * 1000;
const PRICE_MAX_MICROS = 1_000_000_000_000;

/** 范围起点；0 表示全部（从 epoch 0 开始）。 */
export function rangeStart(range: UsageRange, now: number): number {
  return range === 0 ? 0 : now - range * DAY_MS;
}

/** 美元输入 → 每百万 token 的整数 micros；非法返回 null。 */
export function parsePriceInput(raw: string): number | null {
  const text = raw.trim();
  if (!/^\d+(\.\d{1,6})?$/.test(text)) {
    return null;
  }
  const micros = Math.round(Number(text) * 1_000_000);
  if (!Number.isSafeInteger(micros) || micros < 1 || micros > PRICE_MAX_MICROS) {
    return null;
  }
  return micros;
}

/** 美元 micros → 展示金额；整数与常见小数都保持简短。 */
export function formatCost(micros: number): string {
  if (!Number.isFinite(micros) || micros <= 0) {
    return "$0";
  }
  const text = (micros / 1_000_000)
    .toFixed(6)
    .replace(/0+$/, "")
    .replace(/\.$/, "");
  return `$${text}`;
}

export const formatTokens = formatCompactNumber;

function GroupTable({ title, groups }: { title: string; groups: UsageGroup[] }) {
  return (
    <section className="usage-card" aria-label={title}>
      <h2>{title}</h2>
      {groups.length === 0 ? (
        <p className="muted small">暂无数据</p>
      ) : (
        <table className="usage-table">
          <thead>
            <tr>
              <th scope="col">名称</th>
              <th scope="col">运行</th>
              <th scope="col">Token</th>
              <th scope="col">成本</th>
              <th scope="col">未定价</th>
            </tr>
          </thead>
          <tbody>
            {groups.map((group) => (
              <tr key={group.key || "unknown"}>
                <td>{group.label}</td>
                <td>{group.runs}</td>
                <td title={group.tokens.toLocaleString("en-US")}>{formatTokens(group.tokens)}</td>
                <td>{formatCost(group.costMicros)}</td>
                <td>{group.unpricedRuns}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}

function DayTable({ days }: { days: UsageDay[] }) {
  return (
    <section className="usage-card" aria-label="按天">
      <h2>按天</h2>
      {days.length === 0 ? (
        <p className="muted small">暂无数据</p>
      ) : (
        <table className="usage-table">
          <thead>
            <tr>
              <th scope="col">日期</th>
              <th scope="col">运行</th>
              <th scope="col">Token</th>
              <th scope="col">成本</th>
            </tr>
          </thead>
          <tbody>
            {days.map((day) => (
              <tr key={day.day}>
                <td>{day.day}</td>
                <td>{day.runs}</td>
                <td title={day.tokens.toLocaleString("en-US")}>{formatTokens(day.tokens)}</td>
                <td>{formatCost(day.costMicros)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}

/**
 * 用量页：服务端聚合运行 token 与成本，前端只负责范围切换、展示和单价维护。
 *
 * 成本按运行创建时的单价快照估算，改价不会重算历史运行。
 */
export default function UsagePage() {
  const [range, setRange] = useState<UsageRange>(30);
  const [summary, setSummary] = useState<UsageSummary | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [prices, setPrices] = useState<ModelPrice[]>([]);
  const [pricesError, setPricesError] = useState<string | null>(null);
  const [priceModel, setPriceModel] = useState("");
  const [priceValue, setPriceValue] = useState("");
  const [priceError, setPriceError] = useState<string | null>(null);
  const [savingPrice, setSavingPrice] = useState(false);

  const latestSummary = useRef(0);
  const latestPrices = useRef(0);
  const loadSummary = useCallback(async (): Promise<void> => {
    const request = ++latestSummary.current;
    setLoading(true);
    setError(null);
    setSummary(null);
    try {
      const now = Date.now();
      const next = await api.usage.summary(rangeStart(range, now), now);
      if (request === latestSummary.current) setSummary(next);
    } catch (cause) {
      if (request === latestSummary.current) setError(errorMessage(cause));
    } finally {
      if (request === latestSummary.current) setLoading(false);
    }
  }, [range]);

  const loadPrices = useCallback(async (): Promise<void> => {
    const request = ++latestPrices.current;
    try {
      const next = await api.usage.prices.list();
      if (request !== latestPrices.current) return;
      setPrices(next);
      setPricesError(null);
    } catch (cause) {
      if (request === latestPrices.current) setPricesError(errorMessage(cause));
    }
  }, []);

  useEffect(() => {
    void loadSummary();
  }, [loadSummary]);

  useEffect(() => {
    void loadPrices();
  }, [loadPrices]);

  const savePrice = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const modelId = priceModel.trim();
    if (modelId === "") {
      setPriceError("模型 id 不能为空");
      return;
    }
    const micros = parsePriceInput(priceValue);
    if (micros === null) {
      setPriceError("价格必须是大于 0 的美元金额，最多 6 位小数");
      return;
    }
    setSavingPrice(true);
    setPriceError(null);
    try {
      await api.usage.prices.save(modelId, micros);
      setPriceModel("");
      setPriceValue("");
      await loadPrices();
    } catch (cause) {
      setPriceError(errorMessage(cause));
    } finally {
      setSavingPrice(false);
    }
  };

  const removePrice = async (price: ModelPrice) => {
    if (!window.confirm(`删除模型 ${price.modelId} 的单价？`)) {
      return;
    }
    setPriceError(null);
    try {
      await api.usage.prices.remove(price.modelId);
      await loadPrices();
    } catch (cause) {
      setPriceError(errorMessage(cause));
    }
  };

  const totals = summary?.totals ?? null;

  return (
    <div className="page usage-page">
      <PageHeader
        title="用量"
        subtitle="按模型单价估算运行成本；改价只影响之后新建的运行。"
      />

      <div className="usage-range" role="group" aria-label="时间范围">
        {RANGE_OPTIONS.map((option) => (
          <button
            key={option.value}
            type="button"
            className="btn btn-secondary btn-sm"
            aria-pressed={range === option.value}
            onClick={() => setRange(option.value)}
          >
            {option.label}
          </button>
        ))}
      </div>

      {error !== null && (
        <p className="banner error" role="alert">
          {error}
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => void loadSummary()}>
            重试
          </button>
        </p>
      )}

      {loading && summary === null ? (
        <ListSkeleton variant="task" count={3} />
      ) : summary === null ? null : (
        <>
          <div className="usage-totals">
            <div className="usage-stat">
              <span>运行数</span>
              <strong>{totals?.runs ?? 0}</strong>
            </div>
            <div className="usage-stat">
              <span>有用量运行</span>
              <strong>{totals?.runsWithUsage ?? 0}</strong>
            </div>
            <div className="usage-stat">
              <span>总 token</span>
              <strong title={totals?.tokens.toLocaleString("en-US")}>{formatTokens(totals?.tokens ?? 0)}</strong>
            </div>
            <div className="usage-stat">
              <span>估算成本</span>
              <strong>{formatCost(totals?.costMicros ?? 0)}</strong>
            </div>
            <div className="usage-stat">
              <span>未定价运行</span>
              <strong>{totals?.unpricedRuns ?? 0}</strong>
            </div>
          </div>

          {(totals?.unpricedRuns ?? 0) > 0 && (
            <p className="usage-hint">
              有 {totals?.unpricedRuns} 次运行没有单价快照，token 已计入总量但未估算成本。
            </p>
          )}

          {summary.totals.runs === 0 ? (
            <EmptyState
              title="所选时间范围内没有用量记录"
              description="运行智能体后，token 与成本会显示在这里。"
            />
          ) : (
            <div className="usage-grid">
              <GroupTable title="按模型" groups={summary.byModel} />
              <GroupTable title="按智能体" groups={summary.byAgent} />
              <GroupTable title="按房间" groups={summary.byRoom} />
              <DayTable days={summary.byDay} />
            </div>
          )}
        </>
      )}

      <section className="usage-card usage-prices" aria-label="模型单价">
        <h2>模型单价</h2>
        <p className="muted small">
          配置每百万 token 的美元价格；运行创建时快照价格，历史运行不受改价影响。
        </p>
        <form className="usage-price-form" onSubmit={savePrice}>
          <label>
            模型 id
            <input
              className="input"
              value={priceModel}
              onChange={(event) => setPriceModel(event.target.value)}
              placeholder="例如 agnes/agnes-3.0-flash"
              aria-label="模型 id"
            />
          </label>
          <label>
            每百万 token 价格（USD）
            <input
              className="input"
              value={priceValue}
              onChange={(event) => setPriceValue(event.target.value)}
              placeholder="0.15"
              inputMode="decimal"
              aria-label="每百万 token 价格"
            />
          </label>
          <button type="submit" className="btn btn-primary" disabled={savingPrice}>
            {savingPrice ? "保存中…" : "保存价格"}
          </button>
        </form>
        {priceError !== null && (
          <p className="banner error" role="alert">
            {priceError}
          </p>
        )}
        {pricesError !== null && (
          <p className="banner error" role="alert">
            {pricesError}
            <button type="button" className="btn btn-ghost btn-sm" onClick={() => void loadPrices()}>
              重试
            </button>
          </p>
        )}
        {prices.length === 0 ? pricesError === null && (
          <p className="muted small">还没有配置模型单价。</p>
        ) : (
          <table className="usage-table">
            <thead>
              <tr>
                <th scope="col">模型 id</th>
                <th scope="col">价格 / 1M token</th>
                <th scope="col">操作</th>
              </tr>
            </thead>
            <tbody>
              {prices.map((price) => (
                <tr key={price.modelId}>
                  <td>{price.modelId}</td>
                  <td>{formatCost(price.pricePerMillionMicros)}</td>
                  <td className="usage-price-actions">
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      aria-label={`编辑 ${price.modelId}`}
                      onClick={() => {
                        setPriceModel(price.modelId);
                        setPriceValue(String(price.pricePerMillionMicros / 1_000_000));
                        setPriceError(null);
                      }}
                    >
                      编辑
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost danger-text btn-sm"
                      aria-label={`删除 ${price.modelId}`}
                      onClick={() => void removePrice(price)}
                    >
                      删除
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>
    </div>
  );
}
