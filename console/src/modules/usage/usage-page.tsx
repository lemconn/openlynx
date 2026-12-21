import { useState } from "react";
import { useSearchParams } from "react-router-dom";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { Activity, BarChart3, Coins, Layers, Zap } from "lucide-react";
import {
  getGatewayUsage,
  getLocalUsage,
  type ModelUsageBreakdown,
  type UsageAgentId,
  type UsageWindow,
} from "@/shared/api";
import { count, type Copy, type Locale } from "@/shared/i18n";
import { formatCompact, formatUsd } from "@/shared/format";
import { AgentLogo } from "@/modules/connect/agent-dialog";
import { QueryError } from "@/ui/query-error";
import { RefreshButton } from "@/ui/refresh-button";
import { UsageChart } from "./usage-chart";

type UsageTab = "agents" | "gateway";

const AGENT_NAMES: Record<UsageAgentId, string> = {
  "claude-code": "Claude Code",
  codex: "Codex",
  antigravity: "Antigravity",
  opencode: "OpenCode",
  cline: "Cline",
  openclaw: "OpenClaw",
  "deepseek-harness": "DeepSeek Harness",
};

function formatPercent(rate: number): string {
  return `${Math.round(rate * 100)}%`;
}

export function UsagePage({ c, locale }: { c: Copy; locale: Locale }) {
  const [searchParams, setSearchParams] = useSearchParams();
  const tab: UsageTab = searchParams.get("tab") === "gateway" ? "gateway" : "agents";
  const [window, setWindow] = useState<UsageWindow>("30d");
  const [agentFilter, setAgentFilter] = useState<UsageAgentId | null>(null);

  function selectTab(next: UsageTab) {
    setSearchParams(next === "gateway" ? { tab: "gateway" } : {}, { replace: true });
  }

  const localQuery = useQuery({
    queryKey: ["console", "usage", "agents", window, agentFilter],
    queryFn: ({ signal }) => getLocalUsage(window, agentFilter, signal),
    placeholderData: keepPreviousData,
    enabled: tab === "agents",
  });
  const detectedAgents = localQuery.data?.detected_agents ?? (agentFilter ? [agentFilter] : []);

  const gatewayQuery = useQuery({
    queryKey: ["console", "usage", "gateway", window],
    queryFn: ({ signal }) => getGatewayUsage(window, signal),
    enabled: tab === "gateway",
  });

  const windows: { id: UsageWindow; label: string }[] = [
    { id: "7d", label: c.usageWindow7d },
    { id: "30d", label: c.usageWindow30d },
    { id: "month", label: c.usageWindowMonth },
    { id: "all", label: c.usageWindowAll },
  ];

  const activeQuery = tab === "agents" ? localQuery : gatewayQuery;

  return (
    <section className="page-wrap">
      <header className="page-heading">
        <div>
          <h1>{c.usageNav}</h1>
          <p>{c.usageIntro}</p>
        </div>
        <div className="actions">
          <RefreshButton c={c} />
        </div>
      </header>

      <div className="resource-tabs" role="tablist" aria-label={c.usageNav}>
        <button
          type="button"
          role="tab"
          aria-selected={tab === "agents"}
          onClick={() => selectTab("agents")}
        >
          <span>{c.usageLocalAgents}</span>
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={tab === "gateway"}
          onClick={() => selectTab("gateway")}
        >
          <span>{c.usageGateway}</span>
        </button>
      </div>

      <div className="toolbar">
        <div className="filters" role="group" aria-label={c.usageDailyTrend}>
          {windows.map(item => (
            <button
              key={item.id}
              type="button"
              aria-pressed={window === item.id}
              onClick={() => setWindow(item.id)}
            >
              {item.label}
            </button>
          ))}
        </div>

        {tab === "agents" && (detectedAgents.length > 0 || agentFilter !== null) && (
          <div className="filters" role="group" aria-label={c.usageAgent}>
            <button
              type="button"
              aria-pressed={agentFilter === null}
              onClick={() => setAgentFilter(null)}
            >
              {c.usageAllAgents}
            </button>
            {detectedAgents.map(id => (
              <button
                key={id}
                type="button"
                aria-pressed={agentFilter === id}
                onClick={() => setAgentFilter(prev => (prev === id ? null : id))}
              >
                <AgentLogo id={id} />
                <span>{AGENT_NAMES[id] ?? id}</span>
              </button>
            ))}
          </div>
        )}
      </div>

      {activeQuery.isPending ? (
        <div className="card"><p className="loading" role="status">{c.loading}</p></div>
      ) : activeQuery.isError ? (
        <div className="card"><QueryError error={activeQuery.error} retry={() => void activeQuery.refetch()} c={c} /></div>
      ) : tab === "agents" && localQuery.data ? (
        <LocalAgentsContent data={localQuery.data} c={c} locale={locale} />
      ) : tab === "gateway" && gatewayQuery.data ? (
        <GatewayContent data={gatewayQuery.data} c={c} locale={locale} />
      ) : null}
    </section>
  );
}

function LocalAgentsContent({
  data,
  c,
  locale,
}: {
  data: NonNullable<ReturnType<typeof getLocalUsage> extends Promise<infer T> ? T : never>;
  c: Copy;
  locale: Locale;
}) {
  const { summary } = data;
  if (summary.turns === 0 && summary.total_tokens === 0) {
    return (
      <div className="card feedback">
        <BarChart3 />
        <strong>{c.usageNoLocalData}</strong>
        <p>{c.usageNoLocalDataHint}</p>
      </div>
    );
  }

  return (
    <div className="usage-stack">
      <dl className="stats usage-stats">
        <div className="card metric-card">
          <dt><Zap />{c.tokens}</dt>
          <dd title={count(summary.total_tokens, locale)}>{formatCompact(summary.total_tokens, locale)}</dd>
          <small className="metric-sub">
            {c.usageUncachedInput}: {formatCompact(summary.uncached_input_tokens, locale)} · {c.output}: {formatCompact(summary.output_tokens, locale)}
          </small>
        </div>
        <div className="card metric-card">
          <dt><Layers />{c.usageCacheHitRate}</dt>
          <dd>{formatPercent(summary.cache_hit_rate)}</dd>
          <small className="metric-sub">
            {c.usageCacheRead}: {formatCompact(summary.cache_read_tokens, locale)}
          </small>
        </div>
        <div className="card metric-card">
          <dt><Coins />{c.usageEstimatedCost}</dt>
          <dd>{formatUsd(summary.estimated_cost_usd)}</dd>
          <small className="metric-sub">{c.usageSeparateNote}</small>
        </div>
        <div className="card metric-card">
          <dt><Activity />{c.usageTurns}</dt>
          <dd>{count(summary.turns, locale)}</dd>
          <small className="metric-sub">
            {c.usageActiveDays.replace("{n}", count(summary.active_days, locale))}
          </small>
        </div>
      </dl>

      <UsageChart daily={data.daily} c={c} locale={locale} />

      {data.by_agent.length > 0 && (
        <section className="card usage-table-card">
          <div className="card-head">
            <h2>{c.usageByAgent}</h2>
          </div>
          <div className="usage-table-wrap">
            <table className="usage-table">
              <thead>
                <tr>
                  <th>{c.usageAgent}</th>
                  <th className="num">{c.usageTurns}</th>
                  <th className="num">{c.usageUncachedInput}</th>
                  <th className="num">{c.usageCacheRead}</th>
                  <th className="num">{c.output}</th>
                  <th className="num">{c.total}</th>
                  <th className="num">{c.usageCacheHitRate}</th>
                  <th className="num">{c.usageEstimatedCost}</th>
                  <th className="num">{c.usageShare}</th>
                </tr>
              </thead>
              <tbody>
                {data.by_agent.map(row => {
                  const share = summary.total_tokens > 0
                    ? Math.round((row.total_tokens / summary.total_tokens) * 100)
                    : 0;
                  return (
                    <tr key={row.id}>
                      <td>
                        <span className="usage-agent-cell">
                          <AgentLogo id={row.id} />
                          <strong>{row.name}</strong>
                        </span>
                      </td>
                      <td className="mono num">{count(row.turns, locale)}</td>
                      <td className="mono num">{formatCompact(row.uncached_input_tokens, locale)}</td>
                      <td className="mono num">{formatCompact(row.cache_read_tokens, locale)}</td>
                      <td className="mono num">{formatCompact(row.output_tokens, locale)}</td>
                      <td className="mono num"><strong>{formatCompact(row.total_tokens, locale)}</strong></td>
                      <td className="mono num">{formatPercent(row.cache_hit_rate)}</td>
                      <td className="mono num">{formatUsd(row.estimated_cost_usd)}</td>
                      <td className="mono num">{share}%</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </section>
      )}

      <ModelBreakdownTable
        models={data.by_model}
        totalTokens={summary.total_tokens}
        turnsLabel={c.usageTurns}
        c={c}
        locale={locale}
      />

      {data.unpriced_models.length > 0 && (
        <p className="usage-unpriced-note">
          {c.usageUnpricedHint.replace("{models}", data.unpriced_models.join(", "))}
        </p>
      )}
    </div>
  );
}

function GatewayContent({
  data,
  c,
  locale,
}: {
  data: NonNullable<ReturnType<typeof getGatewayUsage> extends Promise<infer T> ? T : never>;
  c: Copy;
  locale: Locale;
}) {
  const { summary } = data;
  if (summary.requests === 0 && summary.mcp_requests === 0) {
    return (
      <div className="card feedback">
        <BarChart3 />
        <strong>{c.usageNoGatewayData}</strong>
        <p>{c.usageNoGatewayDataHint}</p>
      </div>
    );
  }

  const successPct = summary.requests > 0
    ? Math.round((summary.succeeded / summary.requests) * 100)
    : 0;

  return (
    <div className="usage-stack">
      <dl className="stats usage-stats">
        <div className="card metric-card">
          <dt><Zap />{c.tokens}</dt>
          <dd title={count(summary.total_tokens, locale)}>{formatCompact(summary.total_tokens, locale)}</dd>
          <small className="metric-sub">
            {c.usageUncachedInput}: {formatCompact(summary.uncached_input_tokens, locale)} · {c.output}: {formatCompact(summary.output_tokens, locale)}
          </small>
        </div>
        <div className="card metric-card">
          <dt><Layers />{c.usageCacheHitRate}</dt>
          <dd>{formatPercent(summary.cache_hit_rate)}</dd>
          <small className="metric-sub">
            {c.usageCacheRead}: {formatCompact(summary.cache_read_tokens, locale)}
          </small>
        </div>
        <div className="card metric-card">
          <dt><Coins />{c.usageEstimatedCost}</dt>
          <dd>{formatUsd(summary.estimated_cost_usd)}</dd>
          <small className="metric-sub">
            {c.usageActiveDays.replace("{n}", count(summary.active_days, locale))}
          </small>
        </div>
        <div className="card metric-card">
          <dt><Activity />{c.requests}</dt>
          <dd>{count(summary.requests, locale)}</dd>
          <small className="metric-sub">
            {c.usageSuccessRate.replace("{pct}", String(successPct))}
            {summary.mcp_requests > 0 ? ` · ${c.usageMcpCalls.replace("{n}", count(summary.mcp_requests, locale))}` : ""}
          </small>
        </div>
      </dl>

      <UsageChart daily={data.daily} c={c} locale={locale} />

      <ModelBreakdownTable
        models={data.by_model}
        totalTokens={summary.total_tokens}
        turnsLabel={c.requests}
        c={c}
        locale={locale}
      />

      {data.unpriced_models.length > 0 && (
        <p className="usage-unpriced-note">
          {c.usageUnpricedHint.replace("{models}", data.unpriced_models.join(", "))}
        </p>
      )}
    </div>
  );
}

function ModelBreakdownTable({
  models,
  totalTokens,
  turnsLabel,
  c,
  locale,
}: {
  models: ModelUsageBreakdown[];
  totalTokens: number;
  turnsLabel: string;
  c: Copy;
  locale: Locale;
}) {
  if (models.length === 0) return null;
  return (
    <section className="card usage-table-card">
      <div className="card-head">
        <h2>{c.usageByModel}</h2>
      </div>
      <div className="usage-table-wrap">
        <table className="usage-table">
          <thead>
            <tr>
              <th>{c.model}</th>
              <th className="num">{turnsLabel}</th>
              <th className="num">{c.usageUncachedInput}</th>
              <th className="num">{c.usageCacheRead}</th>
              <th className="num">{c.usageCacheWrite}</th>
              <th className="num">{c.output}</th>
              <th className="num">{c.total}</th>
              <th className="num">{c.usageEstimatedCost}</th>
              <th className="num">{c.usageShare}</th>
            </tr>
          </thead>
          <tbody>
            {models.map(row => {
              const share = totalTokens > 0
                ? Math.round((row.total_tokens / totalTokens) * 100)
                : 0;
              return (
                <tr key={row.model}>
                  <td className="mono usage-model-cell">{row.model}</td>
                  <td className="mono num">{count(row.turns, locale)}</td>
                  <td className="mono num">{formatCompact(row.uncached_input_tokens, locale)}</td>
                  <td className="mono num">{formatCompact(row.cache_read_tokens, locale)}</td>
                  <td className="mono num">{formatCompact(row.cache_write_tokens, locale)}</td>
                  <td className="mono num">{formatCompact(row.output_tokens, locale)}</td>
                  <td className="mono num"><strong>{formatCompact(row.total_tokens, locale)}</strong></td>
                  <td className="mono num">{row.priced ? formatUsd(row.estimated_cost_usd) : "—"}</td>
                  <td className="mono num">{share}%</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </section>
  );
}
