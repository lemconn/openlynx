import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  Activity, Check, ChevronRight, Copy as CopyIcon, Grid2X2, Shield, Zap,
} from "lucide-react";
import { Link } from "react-router-dom";
import type { Locale } from "../lib/messages";
import { getActivity, listResources } from "./api";
import { count, type Copy } from "./copy";
import { LlmSnippetBox } from "./llm-snippet";
import { protocols } from "./provider-endpoints";
import { RefreshButton } from "./refresh-button";
import { LogTable, QueryError } from "./request-logs";
import { publicModelName } from "./resource-fields";
import { useToast } from "./toast-context";

function CopyEndpoint({ address, c }: { address: string; c: Copy }) {
  const [state, setState] = useState<"idle" | "copied" | "manual">("idle");
  const notify = useToast();
  async function copy() {
    try {
      await navigator.clipboard.writeText(address);
      setState("copied");
      notify(c.copied);
    } catch {
      setState("manual");
    }
  }
  return (
    <>
      <button type="button" className="button sm" onClick={copy}>
        {state === "copied" ? <Check /> : <CopyIcon />}
        {state === "copied" ? c.copied : c.copy}
      </button>
      {state === "manual" && <span role="status">{c.copyManually}</span>}
    </>
  );
}

export function Overview({ c, locale, passwordSet }: { c: Copy; locale: Locale; passwordSet: boolean }) {
  const [showSteps, setShowSteps] = useState(false);
  const modelsQuery = useQuery({ queryKey: ["console", "list", "models"], queryFn: ({ signal }) => listResources("models", signal) });
  const providersQuery = useQuery({ queryKey: ["console", "list", "providers"], queryFn: ({ signal }) => listResources("providers", signal) });
  const keysQuery = useQuery({ queryKey: ["console", "list", "keys"], queryFn: ({ signal }) => listResources("keys", signal) });
  const activity = useQuery({ queryKey: ["console", "activity"], queryFn: ({ signal }) => getActivity(signal), refetchInterval: 15_000 });

  const origin = import.meta.env.DEV ? import.meta.env.DEV_GATEWAY_ORIGIN : window.location.origin;
  const address = origin + "/v1";
  const models = modelsQuery.data ?? [];
  const providers = providersQuery.data ?? [];
  const keys = keysQuery.data ?? [];
  const sampleModel = models.length ? publicModelName(models[0]) : "your-model";
  const resourcesError = modelsQuery.error ?? providersQuery.error ?? keysQuery.error;

  const steps = [
    { done: providers.length > 0, label: c.stepProvider, to: "/models/providers", meta: providers.length ? count(providers.length, locale) : undefined },
    { done: models.length > 0, label: c.stepModel, to: "/models", meta: models.length ? count(models.length, locale) : undefined },
    { done: keys.length > 0, label: c.stepKey, to: "/keys", meta: keys.length ? count(keys.length, locale) : undefined },
    { done: (activity.data?.summary.requests ?? 0) > 0, label: c.stepRequest, to: "/logs" },
    { done: passwordSet, label: c.stepPassword, to: "/settings" },
  ];
  const doneCount = steps.filter(step => step.done).length;
  const allDone = doneCount === steps.length;
  const nextIndex = steps.findIndex(step => !step.done);
  const progressPct = Math.round((doneCount / steps.length) * 100);

  return (
    <div className="page-wrap">
      <header className="page-heading">
        <div>
          <h1>{c.title}</h1>
          <p>{c.intro}</p>
        </div>
        <div className="actions">
          <RefreshButton c={c} />
        </div>
      </header>

      <div className="ov-grid">
        <section className="c12" aria-label={c.activity}>
          {activity.isPending ? (
            <div className="card"><p className="loading" role="status">{c.loading}</p></div>
          ) : activity.isError ? (
            <div className="card"><QueryError error={activity.error} retry={() => void activity.refetch()} c={c} /></div>
          ) : (
            <dl className="stats">
              <div className="card metric-card">
                <dt><Activity />{c.requests}</dt>
                <dd>{count(activity.data.summary.requests, locale)}</dd>
                <small className="metric-sub">
                  {activity.data.days === 1 ? c.oneDay : c.days.replace("{n}", count(activity.data.days, locale))}
                </small>
              </div>
              <div className="card metric-card">
                <dt><Shield />{c.measured}</dt>
                <dd>{count(activity.data.summary.requests_with_usage, locale)}</dd>
              </div>
              <div className="card metric-card">
                <dt><Zap />{c.tokens}</dt>
                <dd>{count(activity.data.summary.total_tokens, locale)}</dd>
              </div>
            </dl>
          )}
        </section>

        <section className="card c7" aria-label={c.endpoint}>
          <div className="connect-top">
            <h2><Grid2X2 />{c.llmGateway}</h2>
            <small>{c.openaiBase}</small>
          </div>

          <div className="endpoint-row">
            <div className="address">{address}</div>
            <CopyEndpoint address={address} c={c} />
          </div>

          <div className="proto-chips">
            {protocols.map(p => (
              <span key={p.id} className="chip">{p.name}</span>
            ))}
          </div>

          <LlmSnippetBox origin={origin} model={sampleModel} c={c} />
        </section>

        <section className="card c5">
          <div className="card-head">
            <h2>{allDone && !showSteps ? c.setupComplete : c.setupTitle}</h2>
            <div className="setup-head-actions">
              <span className="mono num">{doneCount}/{steps.length}</span>
              {allDone && (
                <button type="button" className="button ghost sm" onClick={() => setShowSteps(prev => !prev)}>
                  {showSteps ? c.hideSteps : c.showSteps}
                </button>
              )}
            </div>
          </div>
          <div className="progress-track" aria-hidden="true">
            <div className="progress-fill" style={{ width: `${progressPct}%` }} />
          </div>
          {allDone && !showSteps ? (
            <p className="setup-done-note">{c.setupComplete}</p>
          ) : (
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
          )}
        </section>

        {resourcesError && (
          <div className="card c12">
            <QueryError
              error={resourcesError}
              retry={() => {
                void modelsQuery.refetch();
                void providersQuery.refetch();
                void keysQuery.refetch();
              }}
              c={c}
            />
          </div>
        )}

        {activity.data && (
          <section className="card c12">
            <div className="card-head">
              <h2>{c.recent}</h2>
              <Link className="quiet" to="/logs">{c.viewLogs}<ChevronRight /></Link>
            </div>
            <LogTable rows={activity.data.recent} c={c} locale={locale} embedded />
          </section>
        )}
      </div>
    </div>
  );
}
