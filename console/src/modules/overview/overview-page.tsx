import { useQuery } from "@tanstack/react-query";
import { Activity, Check, ChevronRight, Coins, Laptop, Terminal, Zap } from "lucide-react";
import { Link } from "react-router-dom";
import type { Locale } from "@/shared/i18n";
import { getActivity, getGatewayUsage, getLocalUsage, listAgents, listResources } from "@/shared/api";
import { count, type Copy } from "@/shared/i18n";
import { formatCompact, formatUsd } from "@/shared/format";
import { RefreshButton } from "@/ui/refresh-button";
import { LogTable } from "@/modules/logs/logs-page";
import { QueryError } from "@/ui/query-error";

export function Overview({ c, locale }: { c: Copy; locale: Locale }) {
  const modelsQuery = useQuery({ queryKey: ["console", "list", "models"], queryFn: ({ signal }) => listResources("models", signal) });
  const providersQuery = useQuery({ queryKey: ["console", "list", "providers"], queryFn: ({ signal }) => listResources("providers", signal) });
  const activity = useQuery({ queryKey: ["console", "activity"], queryFn: ({ signal }) => getActivity(signal), refetchInterval: 15_000 });
  const gatewayUsage = useQuery({
    queryKey: ["console", "usage", "gateway", "7d"],
    queryFn: ({ signal }) => getGatewayUsage("7d", signal),
    refetchInterval: 15_000,
  });
  const localUsage = useQuery({
    queryKey: ["console", "usage", "agents", "7d", null],
    queryFn: ({ signal }) => getLocalUsage("7d", null, signal),
    staleTime: 10_000,
    refetchInterval: 30_000,
  });
  const agentsQuery = useQuery({
    queryKey: ["console", "agents"],
    queryFn: ({ signal }) => listAgents(signal),
    staleTime: 10_000,
  });

  const models = modelsQuery.data ?? [];
  const providers = providersQuery.data ?? [];
  const agents = agentsQuery.data ?? [];
  const resourcesError = modelsQuery.error ?? providersQuery.error;

  const gwSummary = gatewayUsage.data?.summary;
  const gwRequests = gwSummary?.requests ?? activity.data?.summary.requests ?? 0;
  const gwSuccessPct = gwRequests > 0 && gwSummary
    ? Math.round((gwSummary.succeeded / gwRequests) * 100)
    : 0;
  const gwTokens = gwSummary?.total_tokens ?? activity.data?.summary.total_tokens ?? 0;
  const gwCost = gwSummary?.estimated_cost_usd ?? 0;

  const agentSummary = localUsage.data?.summary;
  const agentTokens = agentSummary?.total_tokens ?? 0;
  const agentCost = agentSummary?.estimated_cost_usd ?? 0;
  const detectedCount = agents.filter(agent => agent.detected).length;
  const connectedCount = agents.filter(agent => agent.connected).length;

  const setupReady =
    !providersQuery.isPending &&
    !modelsQuery.isPending &&
    !gatewayUsage.isPending &&
    !agentsQuery.isPending;

  const steps = [
    { done: providers.length > 0 || models.length > 0, label: c.stepProvider, to: "/models/providers", meta: providers.length ? count(providers.length, locale) : undefined },
    { done: models.length > 0, label: c.stepModel, to: "/models", meta: models.length ? count(models.length, locale) : undefined },
    { done: gwRequests > 0 || (activity.data?.recent.length ?? 0) > 0 || connectedCount > 0, label: c.stepConnectOrTest, to: "/connect" },
  ];
  const doneCount = steps.filter(step => step.done).length;
  const allDone = doneCount === steps.length;
  const nextIndex = steps.findIndex(step => !step.done);
  const progressPct = Math.round((doneCount / steps.length) * 100);
  const sevenDays = c.days.replace("{n}", count(7, locale));

  return (
    <div className="page-wrap">
      <header className="page-heading">
        <div>
          <h1>{c.overview}</h1>
          <p>{c.overviewIntro}</p>
        </div>
        <div className="actions">
          <RefreshButton c={c} />
        </div>
      </header>

      <div className="ov-grid">
        <section className="c12" aria-label={c.activity}>
          {gatewayUsage.isError && activity.isError ? (
            <div className="card">
              <QueryError
                error={gatewayUsage.error ?? activity.error}
                retry={() => {
                  void gatewayUsage.refetch();
                  void activity.refetch();
                }}
                c={c}
              />
            </div>
          ) : (
            <div className="stats ov-stats">
              <Link className="card metric-card metric-card-clickable" to="/logs">
                <span className="metric-label">
                  <Activity />
                  {c.ovGatewayRequests}
                  <span className="metric-head-link" aria-hidden="true">
                    <ChevronRight />
                  </span>
                </span>
                <strong className="metric-value">
                  {gatewayUsage.isPending && activity.isPending ? "—" : count(gwRequests, locale)}
                </strong>
                <small className="metric-sub">
                  {sevenDays}
                  {gwRequests > 0 && gwSummary ? ` · ${c.usageSuccessRate.replace("{pct}", String(gwSuccessPct))}` : ""}
                </small>
              </Link>
              <Link className="card metric-card metric-card-clickable" to="/usage?tab=gateway">
                <span className="metric-label">
                  <Zap />
                  {c.ovGatewayTokens}
                  <span className="metric-head-link" aria-hidden="true">
                    <ChevronRight />
                  </span>
                </span>
                <strong className="metric-value" title={count(gwTokens, locale)}>
                  {gatewayUsage.isPending && activity.isPending ? "—" : formatCompact(gwTokens, locale)}
                </strong>
                <small className="metric-sub">
                  {sevenDays} · {formatUsd(gwCost)}
                </small>
              </Link>
              <Link className="card metric-card metric-card-clickable" to="/usage">
                <span className="metric-label">
                  <Coins />
                  {c.ovAgentTokens}
                  <span className="metric-head-link" aria-hidden="true">
                    <ChevronRight />
                  </span>
                </span>
                <strong className="metric-value" title={count(agentTokens, locale)}>
                  {localUsage.isPending ? "—" : formatCompact(agentTokens, locale)}
                </strong>
                <small className="metric-sub">
                  {localUsage.isPending ? c.loading : `${sevenDays} · ${formatUsd(agentCost)}`}
                </small>
              </Link>
              <Link className="card metric-card metric-card-clickable" to="/connect">
                <span className="metric-label">
                  {connectedCount > 0 ? <Laptop /> : <Terminal />}
                  {c.localAgents}
                  <span className="metric-head-link" aria-hidden="true">
                    <ChevronRight />
                  </span>
                </span>
                <strong className="metric-value">
                  {agentsQuery.isPending ? "—" : `${connectedCount} / ${detectedCount}`}
                </strong>
                <small className="metric-sub">
                  {agentsQuery.isPending
                    ? c.loading
                    : c.ovAgentsSub
                        .replace("{connected}", count(connectedCount, locale))
                        .replace("{detected}", count(detectedCount, locale))}
                </small>
              </Link>
            </div>
          )}
        </section>

        {setupReady && !allDone && (
          <section className="card c12">
            <div className="card-head">
              <h2>{c.setupTitle}</h2>
              <div className="setup-head-actions">
                <span className="mono num">{doneCount}/{steps.length}</span>
              </div>
            </div>
            <div className="progress-track" aria-hidden="true">
              <div className="progress-fill" style={{ width: `${progressPct}%` }} />
            </div>
            <div className="setup-card">
              <ol className="setup-steps">
                {steps.map((step, i) => (
                  <li key={step.label} style={{ padding: 0 }}>
                    <Link
                      to={step.to}
                      className={step.done ? "step-done" : i === nextIndex ? "step-next" : undefined}
                      style={{ width: "100%" }}
                    >
                      <span className="step-mark">{step.done && <Check />}</span>
                      <span className="step-label">{step.label}</span>
                      <span className="step-meta">
                        {step.done ? (step.meta ?? c.stepDone) : (
                          <>
                            {c.stepSetUp}
                            <ChevronRight />
                          </>
                        )}
                      </span>
                    </Link>
                  </li>
                ))}
              </ol>
            </div>
          </section>
        )}

        {resourcesError && (
          <div className="card c12">
            <QueryError
              error={resourcesError}
              retry={() => {
                void modelsQuery.refetch();
                void providersQuery.refetch();
              }}
              c={c}
            />
          </div>
        )}

        {activity.data && (
          <section className="card c12">
            <div className="card-head">
              <h2>{c.recentGatewayRequests}</h2>
              <Link className="quiet" to="/logs">{c.viewLogs}<ChevronRight /></Link>
            </div>
            <LogTable rows={activity.data.recent} c={c} locale={locale} embedded />
          </section>
        )}
      </div>
    </div>
  );
}
