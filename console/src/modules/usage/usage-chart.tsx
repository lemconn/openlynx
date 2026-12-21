import { useState } from "react";
import type { DailyUsagePoint } from "@/shared/api";
import { count, type Copy, type Locale } from "@/shared/i18n";

export type ChartMetric = "tokens" | "cost";

function formatUsd(cost: number): string {
  if (cost === 0) return "$0.00";
  if (cost < 0.01) return "$" + cost.toFixed(4);
  return "$" + cost.toFixed(2);
}

function shortDate(iso: string): string {
  return iso.length >= 10 ? iso.slice(5) : iso;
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
  const [activeDate, setActiveDate] = useState<string | null>(null);

  if (daily.length === 0) return null;

  const maxVal = Math.max(
    ...daily.map(d => (metric === "tokens" ? d.total_tokens : d.estimated_cost_usd)),
    metric === "tokens" ? 1 : 0.0001,
  );
  const selected =
    daily.find(d => d.date === activeDate) ??
    [...daily].reverse().find(d => d.total_tokens > 0 || d.turns > 0) ??
    daily[daily.length - 1];

  const labelStep = daily.length > 20 ? 5 : daily.length > 10 ? 2 : 1;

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
          <span className="mono usage-readout-date">{selected.date}</span>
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
        {daily.map((day, index) => {
          const val = metric === "tokens" ? day.total_tokens : day.estimated_cost_usd;
          const pct = val <= 0 ? 0 : Math.max(4, Math.round((val / maxVal) * 100));
          const isSelected = selected?.date === day.date;
          const showLabel = index === 0 || index === daily.length - 1 || index % labelStep === 0;
          return (
            <button
              key={day.date}
              type="button"
              role="listitem"
              className={"usage-bar-col" + (isSelected ? " active" : "")}
              aria-label={`${day.date}: ${count(day.total_tokens, locale)} ${c.tokens}, ${formatUsd(day.estimated_cost_usd)}`}
              onMouseEnter={() => setActiveDate(day.date)}
              onFocus={() => setActiveDate(day.date)}
              onClick={() => setActiveDate(day.date)}
            >
              <span className="usage-bar-track">
                <span className="usage-bar-fill" style={{ height: `${pct}%` }} />
              </span>
              <span className="usage-bar-label mono">{showLabel ? shortDate(day.date) : ""}</span>
            </button>
          );
        })}
      </div>
    </section>
  );
}
