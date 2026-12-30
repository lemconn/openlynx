import { useEffect, useState } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import { ChevronRight, FileText, Search, X } from "lucide-react";
import { formatDuration } from "@/shared/format";
import type { Locale } from "@/shared/i18n";
import { getLogs, type RequestLog } from "@/shared/api";
import { count, type Copy } from "@/shared/i18n";
import { Dialog } from "@/ui/dialog";
import { protocolDisplayName } from "@/shared/endpoints";
import { ProviderTile } from "@/ui/provider-logo";
import { QueryError } from "@/ui/query-error";
import { RefreshButton } from "@/ui/refresh-button";

interface Language { c: Copy; locale: Locale }

function protocol(log: RequestLog) {
  return protocolDisplayName(log.protocol);
}

function result(log: RequestLog, c: Copy) {
  const names: Record<string, string> = {
    complete: c.success,
    error: c.error,
    cancelled: c.cancelled,
    timeout: c.timeout,
  };
  return names[log.outcome] ?? log.outcome;
}

function outcomeTone(outcome: string) {
  if (outcome === "complete") return "ok";
  if (outcome === "cancelled") return "";
  return "err";
}

function target(log: RequestLog) {
  return log.model ?? ("#" + log.id);
}

function usageState(state: string | null, c: Copy) {
  switch (state) {
    case "complete": return c.usageStateComplete;
    case "partial": return c.usageStatePartial;
    case "missing": return c.usageStateMissing;
    case "invalid": return c.usageStateInvalid;
    case "not_attempted": return c.usageStateNotAttempted;
    default: return state ?? "—";
  }
}

function DetailsContent({ log, c, locale }: Language & { log: RequestLog }) {
  const fields: [string, string | number | null][] = [
    ["ID", "#" + log.id],
    [c.time, new Date(log.timestamp_ms).toLocaleString(locale)],
    [c.type, log.kind === "model" ? c.model : String(log.kind).toUpperCase()],
    [c.result, result(log, c)],
    [c.status, log.status || "—"],
    ...(log.upstream_status != null ? [[c.upstreamStatus, log.upstream_status] as [string, number]] : []),
    [c.duration, formatDuration(log.duration_ms)],
    [c.model, log.model],
    [c.protocol, protocol(log)],
    ...(log.upstream_protocol ? [[c.upstreamProtocol, protocolDisplayName(log.upstream_protocol)] as [string, string]] : []),
    ...(log.error_code ? [[c.errorCode, log.error_code] as [string, string]] : []),
    [c.usage, usageState(log.usage_state, c)],
    [c.input, count(log.input_tokens, locale)],
    ...(log.cache_read_tokens ? [[c.cacheRead, count(log.cache_read_tokens, locale)] as [string, string]] : []),
    ...(log.cache_write_tokens ? [[c.cacheWrite, count(log.cache_write_tokens, locale)] as [string, string]] : []),
    [c.output, count(log.output_tokens, locale)],
    [c.total, count(log.total_tokens, locale)],
  ];
  const hasSplit = log.input_tokens !== null && log.output_tokens !== null && (log.input_tokens + log.output_tokens) > 0;
  return (
    <>
      <div style={{ display: "flex", alignItems: "center", gap: "10px" }}>
        <ProviderTile provider={log.model} kind="model" />
        <strong className="mono" style={{ fontSize: "14px", overflowWrap: "anywhere" }}>{target(log)}</strong>
        <span className={"chip " + outcomeTone(log.outcome)} style={{ marginLeft: "auto" }}>
          <i />{result(log, c)}
        </span>
      </div>
      {log.error_detail && (
        <div className="log-diagnostic">
          <div className="log-diagnostic-head">
            <span>{c.errorDetail}</span>
            {log.error_code && <code className="mono">{log.error_code}</code>}
          </div>
          <p className="mono">{log.error_detail}</p>
        </div>
      )}
      {hasSplit && (
        <div className="token-viz">
          <div className="tokbar" aria-hidden="true">
            <i style={{ flex: log.input_tokens! }} />
            <i style={{ flex: Math.max(log.output_tokens!, (log.input_tokens! || 1) * 0.02) }} />
          </div>
          <div className="tokleg">
            <span><i style={{ background: "var(--line-strong)" }} />{c.inputShort}: <strong className="mono">{count(log.input_tokens, locale)}</strong></span>
            <span><i style={{ background: "var(--text)" }} />{c.outputShort}: <strong className="mono">{count(log.output_tokens, locale)}</strong></span>
          </div>
        </div>
      )}
      <dl>
        {fields.map(([name, value]) => (
          <div key={name}>
            <dt>{name}</dt>
            <dd>{value ?? "—"}</dd>
          </div>
        ))}
      </dl>
      {log.usage_state === "missing" && <p style={{ fontSize: "12.5px", color: "var(--text-3)" }}>{c.missing}</p>}
      {log.usage_state === "partial" && <p style={{ fontSize: "12.5px", color: "var(--text-3)" }}>{c.partial}</p>}
    </>
  );
}

export function LogTable({ rows, c, locale, searched = false, embedded = false }: Language & {
  rows: RequestLog[]; searched?: boolean; embedded?: boolean;
}) {
  const [selected, select] = useState<RequestLog | null>(null);

  useEffect(() => {
    if (embedded || !selected) return;
    function onKeyDown(event: KeyboardEvent) {
      if (event.key === "Escape" && !document.querySelector("dialog[open]")) {
        event.preventDefault();
        select(null);
      }
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [embedded, selected]);

  const content = rows.length ? (
    <div className="table-scroll">
      <table>
        <thead>
          <tr>
            <th>{c.model}</th>
            <th className="secondary-col">{c.protocol}</th>
            <th className="optional-col">{c.total}</th>
            <th>{c.result}</th>
            <th className="duration-col">{c.duration}</th>
            <th><span className="visually-hidden">{c.details}</span></th>
          </tr>
        </thead>
        <tbody>
          {rows.map(log => {
            const time = new Date(log.timestamp_ms);
            const durPct = Math.min(100, Math.max(4, log.duration_ms / 60));
            const isSelected = !embedded && selected?.id === log.id;
            return (
              <tr key={log.id} className={isSelected ? "selected" : undefined} onClick={() => select(log)}>
                <td>
                  <button
                    type="button"
                    className="target"
                    aria-label={log.model ?? `${c.unresolvedModel} #${log.id}`}
                    onClick={event => { event.stopPropagation(); select(log); }}
                  >
                    <ProviderTile provider={log.model} kind="model" size="sm" />
                    <span>
                      {log.model ? (
                        <strong className="mono">{log.model}</strong>
                      ) : (
                        <strong style={{ color: "var(--text-2)" }}>{c.unresolvedModel}</strong>
                      )}
                      <small>{time.toLocaleString(locale, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit", hourCycle: "h23" })}</small>
                    </span>
                  </button>
                </td>
                <td className="secondary-col">
                  <span style={{ color: "var(--text-2)" }}>{protocol(log)}</span>
                </td>
                <td className="optional-col">
                  <span className="mono num" style={{ color: "var(--text-2)" }}>{count(log.total_tokens, locale)}</span>
                </td>
                <td>
                  <span className={"chip " + outcomeTone(log.outcome)}>
                    <i />{result(log, c)} {log.status ? <span className="mono">· {log.status}</span> : "—"}
                  </span>
                </td>
                <td className="duration-col">
                  <span className={"dur-cell" + (log.duration_ms > 5000 ? " slow" : "")}>
                    <span className="dur-bar" aria-hidden="true"><b style={{ width: `${durPct}%` }} /></span>
                    {formatDuration(log.duration_ms)}
                  </span>
                </td>
                <td><ChevronRight aria-hidden="true" /></td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  ) : (
    <div className="feedback">
      <FileText />
      <strong>{searched ? c.noMatch : c.noRequests}</strong>
      {!searched && <p>{c.firstCall}</p>}
    </div>
  );

  if (embedded) {
    return (
      <>
        {content}
        {selected && (
          <Dialog title={c.details} closeLabel={c.close} onClose={() => select(null)}>
            <DetailsContent log={selected} c={c} locale={locale} />
          </Dialog>
        )}
      </>
    );
  }

  return (
    <div className={"logs-layout" + (selected ? " has-inspector" : "")}>
      <div className="panel logs-table-pane">{content}</div>
      {selected && (
        <aside className="inspector-pane" role="dialog" aria-label={c.details}>
          <div className="inspector-head">
            <h3>{c.details}</h3>
            <button type="button" className="icon-button sm" aria-label={c.close} onClick={() => select(null)}>
              <X />
            </button>
          </div>
          <div className="inspector-body">
            <DetailsContent log={selected} c={c} locale={locale} />
          </div>
        </aside>
      )}
    </div>
  );
}

const pageSize = 50;
export function Logs({ c, locale }: Language) {
  const [search, setSearch] = useState("");
  const [failedOnly, setFailedOnly] = useState(false);

  const query = useInfiniteQuery({
    queryKey: ["console", "logs"],
    initialPageParam: undefined as number | undefined,
    queryFn: ({ pageParam, signal }) => getLogs(pageSize + 1, pageParam, signal),
    getNextPageParam: page => page.length > pageSize ? page[pageSize - 1].id : undefined,
  });
  const rows = query.data?.pages.flatMap(page => page.slice(0, pageSize)) ?? [];
  const term = search.trim().toLowerCase();
  const filtered = rows.filter(log => {
    if (failedOnly && log.outcome === "complete") return false;
    if (!term) return true;
    return [
      log.id,
      target(log),
      log.kind,
      log.protocol,
      protocol(log),
      log.upstream_protocol,
      log.upstream_protocol ? protocolDisplayName(log.upstream_protocol) : null,
      log.upstream_status,
      log.error_code,
      log.error_detail,
      log.outcome,
      result(log, c),
      log.status,
    ].some(value => value != null && String(value).toLowerCase().includes(term));
  });

  return (
    <section className="page-wrap">
      <header className="page-heading">
        <div>
          <h1>{c.requestsTitle}</h1>
          <p>{c.requestsInfo}</p>
        </div>
        <div className="actions">
          <RefreshButton c={c} />
        </div>
      </header>
      <div className="toolbar">
        <label className="list-search">
          <Search />
          <input
            id="log-search"
            type="search"
            aria-label={c.search}
            placeholder={c.search}
            value={search}
            onChange={event => setSearch(event.target.value)}
          />
        </label>
        <div className="filters" role="group" aria-label={c.result}>
          <button type="button" aria-pressed={!failedOnly} onClick={() => setFailedOnly(false)}>{c.allOutcomes}</button>
          <button type="button" aria-pressed={failedOnly} onClick={() => setFailedOnly(true)}>{c.failedOnly}</button>
        </div>
        {query.data && (
          <small className="toolbar-meta">
            {(term || failedOnly ? c.matches : c.loaded).replace("{n}", count(filtered.length, locale))}
          </small>
        )}
      </div>
      {query.isPending ? (
        <p className="loading" role="status">{c.loading}</p>
      ) : query.isError && !query.isFetchNextPageError ? (
        <QueryError error={query.error} retry={() => void query.refetch()} c={c} />
      ) : (
        <>
          <LogTable rows={filtered} searched={Boolean(term || failedOnly)} c={c} locale={locale} />
          {query.isFetchNextPageError && <QueryError error={query.error} retry={() => void query.fetchNextPage()} c={c} />}
          {query.hasNextPage && !query.isFetchNextPageError && (
            <button
              type="button"
              className="button load-more"
              disabled={query.isFetching}
              onClick={() => void query.fetchNextPage()}
            >
              {query.isFetchingNextPage ? c.loading : c.more}
            </button>
          )}
        </>
      )}
    </section>
  );
}
