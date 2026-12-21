import { useState } from "react";
import type { DailyUsagePoint } from "@/shared/api";
import { count, type Copy, type Locale } from "@/shared/i18n";
import { formatUsd } from "@/shared/format";

export type ChartMetric = "tokens" | "cost";

interface ChartBucket {
  key: string;
  label: string;
  readoutDate: string;
  turns: number;
  cache_read_tokens: number;
  output_tokens: number;
  total_tokens: number;
  estimated_cost_usd: number;
}

function shortDate(iso: string): string {
  return iso.length >= 10 ? iso.slice(5) : iso;
}

function sumPoints(
  points: DailyUsagePoint[],
  key: string,
  label: string,
  readoutDate: string,
): ChartBucket {
  let turns = 0;
  let cache_read_tokens = 0;
  let output_tokens = 0;
  let total_tokens = 0;
  let estimated_cost_usd = 0;
  for (const p of points) {
    turns += p.turns;
    cache_read_tokens += p.cache_read_tokens;
    output_tokens += p.output_tokens;
    total_tokens += p.total_tokens;
    estimated_cost_usd += p.estimated_cost_usd;
  }
  return {
    key,
    label,
    readoutDate,
    turns,
    cache_read_tokens,
    output_tokens,
    total_tokens,
    estimated_cost_usd,
  };
}

function buildChartBuckets(daily: DailyUsagePoint[]): ChartBucket[] {
  if (daily.length <= 45) {
    return daily.map(d => ({
      key: d.date,
      label: shortDate(d.date),
      readoutDate: d.date,
      turns: d.turns,
      cache_read_tokens: d.cache_read_tokens,
      output_tokens: d.output_tokens,
      total_tokens: d.total_tokens,
      estimated_cost_usd: d.estimated_cost_usd,
    }));
  }

  if (daily.length <= 180) {
    const step = Math.ceil(daily.length / 40);
    const out: ChartBucket[] = [];
    for (let i = 0; i < daily.length; i += step) {
      const slice = daily.slice(i, i + step);
      const first = slice[0].date;
      const last = slice[slice.length - 1].date;
      out.push(
        sumPoints(
          slice,
          first,
          shortDate(first),
          first === last ? first : `${first} – ${last}`,
        ),
      );
    }
    return out;
  }

  const byMonth = new Map<string, DailyUsagePoint[]>();
  for (const d of daily) {
    const ym = d.date.slice(0, 7);
    const list = byMonth.get(ym);
    if (list) list.push(d);
    else byMonth.set(ym, [d]);
  }
  const monthEntries = [...byMonth.entries()];
  if (monthEntries.length <= 48) {
    return monthEntries.map(([ym, slice]) => sumPoints(slice, ym, ym, ym));
  }

  const step = Math.ceil(monthEntries.length / 48);
  const out: ChartBucket[] = [];
  for (let i = 0; i < monthEntries.length; i += step) {
    const chunk = monthEntries.slice(i, i + step);
    const firstYm = chunk[0][0];
    const lastYm = chunk[chunk.length - 1][0];
    const points = chunk.flatMap(([, list]) => list);
    out.push(
      sumPoints(
        points,
        firstYm,
        firstYm,
        firstYm === lastYm ? firstYm : `${firstYm} – ${lastYm}`,
      ),
    );
  }
  return out;
}

export function UsageChart({
  daily,
  c,
  locale,
}: {
  daily: DailyUsagePoint[];
  c: Copy;
  locale: Locale;
}) {
  const [metric, setMetric] = useState<ChartMetric>("tokens");
  const [activeKey, setActiveKey] = useState<string | null>(null);

  if (daily.length === 0) return null;

  const buckets = buildChartBuckets(daily);
  const maxVal = Math.max(
    ...buckets.map(b => (metric === "tokens" ? b.total_tokens : b.estimated_cost_usd)),
    metric === "tokens" ? 1 : 0.0001,
  );
  const selected =
    buckets.find(b => b.key === activeKey) ??
    [...buckets].reverse().find(b => b.total_tokens > 0 || b.turns > 0) ??
    buckets[buckets.length - 1];

  const labelStep = Math.max(1, Math.ceil(buckets.length / 7));

  return (
    <section className="card usage-chart-card">
      <div className="card-head">
        <div>
          <h2>{c.usageDailyTrend}</h2>
        </div>
        <div className="filters" role="group" aria-label={c.usageDailyTrend}>
          <button
            type="button"
            aria-pressed={metric === "tokens"}
            onClick={() => setMetric("tokens")}
          >
            {c.usageMetricTokens}
          </button>
          <button
            type="button"
            aria-pressed={metric === "cost"}
            onClick={() => setMetric("cost")}
          >
            {c.usageMetricCost}
          </button>
        </div>
      </div>

      {selected && (
        <div className="usage-day-readout" aria-live="polite">
          <span className="mono usage-readout-date">{selected.readoutDate}</span>
          <span>
            {c.tokens}: <strong className="mono num">{count(selected.total_tokens, locale)}</strong>
          </span>
          <span>
            {c.usageCacheRead}: <strong className="mono num">{count(selected.cache_read_tokens, locale)}</strong>
          </span>
          <span>
            {c.output}: <strong className="mono num">{count(selected.output_tokens, locale)}</strong>
          </span>
          <span>
            {c.usageEstimatedCost}: <strong className="mono num">{formatUsd(selected.estimated_cost_usd)}</strong>
          </span>
        </div>
      )}

      <div className="usage-bars" role="list" aria-label={c.usageDailyTrend}>
        {buckets.map((bucket, index) => {
          const val = metric === "tokens" ? bucket.total_tokens : bucket.estimated_cost_usd;
          const pct = val <= 0 ? 0 : Math.max(4, Math.round((val / maxVal) * 100));
          const isSelected = selected?.key === bucket.key;
          const isLast = index === buckets.length - 1;
          const nearLast = !isLast && buckets.length - 1 - index < Math.ceil(labelStep / 2);
          const showLabel = index === 0 || isLast || (!nearLast && index % labelStep === 0);
          return (
            <button
              key={bucket.key}
              type="button"
              role="listitem"
              className={"usage-bar-col" + (isSelected ? " active" : "")}
              aria-label={`${bucket.readoutDate}: ${count(bucket.total_tokens, locale)} ${c.tokens}, ${formatUsd(bucket.estimated_cost_usd)}`}
              onMouseEnter={() => setActiveKey(bucket.key)}
              onFocus={() => setActiveKey(bucket.key)}
              onClick={() => setActiveKey(bucket.key)}
            >
              <span className="usage-bar-track">
                <span className="usage-bar-fill" style={{ height: `${pct}%` }} />
              </span>
              <span className="usage-bar-label mono">{showLabel ? bucket.label : ""}</span>
            </button>
          );
        })}
      </div>
    </section>
  );
}
