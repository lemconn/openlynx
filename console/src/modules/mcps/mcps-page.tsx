import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ChevronRight, Copy as CopyIcon, Eye, EyeOff, Plug, Plus, Search } from "lucide-react";
import { deleteResource, listResources, saveResource, type Resource } from "@/shared/api";
import { viewResource } from "@/shared/catalog";
import type { Copy } from "@/shared/i18n";
import { Dialog, type DialogLayout } from "@/ui/dialog";
import { ProviderTile } from "@/ui/provider-logo";
import { QueryError } from "@/ui/query-error";
import { useToast } from "@/ui/toast-context";
import { McpForm } from "./mcp-form";

type McpSelection =
  | { mode: "create" }
  | { mode: "detail" | "edit"; row: Resource }
  | { mode: "delete"; row: Resource; fromDetail?: boolean };

export function McpsPage({ c }: { c: Copy }) {
  const [search, setSearch] = useState("");
  const [selection, select] = useState<McpSelection | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [revealedEnv, setRevealedEnv] = useState<Record<string, boolean>>({});

  const client = useQueryClient();
  const notify = useToast();
  const list = useQuery({ queryKey: ["console", "list", "mcps"], queryFn: ({ signal }) => listResources("mcps", signal) });

  const rows = list.data ?? [];
  const term = search.trim().toLowerCase();
  const entries = rows
    .map(row => ({ row, view: viewResource("mcps", row, [], c) }))
    .filter(({ row, view }) => !term || [row.id, view.title, ...view.columns].flat().some(value => value.toLowerCase().includes(term)));

  const origin = import.meta.env.DEV ? import.meta.env.DEV_GATEWAY_ORIGIN : window.location.origin;
  const row = selection && "row" in selection ? selection.row : undefined;
  const detail = row && viewResource("mcps", row, [], c);

  function open(next: McpSelection | null) {
    setError("");
    setRevealedEnv({});
    select(next);
  }

  async function write(operation: () => Promise<Resource | void>, toastMessage?: string) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await operation();
      select(null);
      if (toastMessage) notify(toastMessage);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
      void client.invalidateQueries({ queryKey: ["console"] });
    }
  }

  const dialogLayout: DialogLayout = selection?.mode === "delete" ? "compact" : "default";
  const formHandlesError = Boolean(selection && (selection.mode === "create" || selection.mode === "edit"));

  return (
    <section className="page-wrap">
      <header className="page-heading">
        <div>
          <h1>{c.mcpServers}</h1>
          <p>{c.mcpIntro}</p>
        </div>
        <div className="actions">
          <button
            type="button"
            className="button primary"
            disabled={list.data === undefined || busy}
            onClick={() => open({ mode: "create" })}
          >
            <Plus />{c.addServer}
          </button>
        </div>
      </header>

      <div className="toolbar">
        <label className="list-search">
          <Search />
          <input
            type="search"
            aria-label={c.searchEntries}
            placeholder={c.searchEntries}
            value={search}
            onChange={e => setSearch(e.target.value)}
          />
        </label>
      </div>

      {error && !selection && <p role="alert" className="form-error" style={{ marginBottom: 14 }}>{error}</p>}

      {list.isError ? (
        <QueryError error={list.error} retry={() => void list.refetch()} c={c} />
      ) : list.data === undefined ? (
        <p className="loading" role="status">{c.loading}</p>
      ) : (
        <div className="panel">
          {entries.length ? (
            <div className="table-scroll">
              <table>
                <thead>
                  <tr>
                    <th>{c.server}</th>
                    <th>{c.allowedTools}</th>
                    <th className="optional-col">{c.upstreamTarget}</th>
                    <th><span className="visually-hidden">{c.details}</span></th>
                  </tr>
                </thead>
                <tbody>
                  {entries.map(({ row: itemRow, view }) => (
                    <tr key={itemRow.id} onClick={() => open({ mode: "detail", row: itemRow })}>
                      <td>
                        <button
                          type="button"
                          className="target"
                          aria-label={view.title}
                          onClick={e => { e.stopPropagation(); open({ mode: "detail", row: itemRow }); }}
                        >
                          <ProviderTile provider={`${itemRow.id} ${itemRow.url ?? ""}`} kind="mcp" />
                          <span>
                            <strong className="mono">{view.title}</strong>
                            {view.subtitle && <small>{view.subtitle}</small>}
                          </span>
                        </button>
                      </td>
                      <td>
                        <span className="chip mono">{c.toolsCount.replace("{n}", String(view.columns[0]))}</span>
                      </td>
                      <td className="optional-col">
                        <span className="mono" style={{ color: "var(--text-2)", fontSize: "12.5px" }}>{view.columns[1]}</span>
                      </td>
                      <td><ChevronRight aria-hidden="true" /></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : (
            <div className="feedback">
              <Plug />
              <strong>{term ? c.noResults : c.noResources}</strong>
              {term ? (
                <button type="button" className="button sm" onClick={() => setSearch("")}>
                  {c.clearSearch}
                </button>
              ) : (
                <button type="button" className="button primary sm" onClick={() => open({ mode: "create" })}>
                  <Plus />{c.addServer}
                </button>
              )}
            </div>
          )}
        </div>
      )}

      {selection && (
        <Dialog
          key={dialogLayout}
          layout={dialogLayout}
          title={
            selection.mode === "delete" ? c.confirmDelete :
            selection.mode === "create" ? c.addServer :
            detail?.title ?? c.mcpServers
          }
          closeLabel={c.close}
          busy={busy}
          onClose={() => open(null)}
        >
          {(selection.mode === "create" || selection.mode === "edit") && (
            <McpForm
              row={row}
              busy={busy}
              error={error}
              c={c}
              cancel={() => open(null)}
              onSave={body => void write(() => saveResource("mcps", row?.id, body), c.saved)}
            />
          )}

          {selection.mode === "detail" && detail && (
            <>
              <dl>
                {detail.details.map(([name, value]) => (
                  <div key={name}>
                    <dt>{name}</dt>
                    <dd>
                      {Array.isArray(value) ? (
                        <ul className="tool-names" aria-label={name}>
                          {value.map(item => <li key={item}>{item}</li>)}
                        </ul>
                      ) : value}
                    </dd>
                  </div>
                ))}
                {selection.row.env && Object.keys(selection.row.env).length > 0 && (
                  <div>
                    <dt>{c.envVars}</dt>
                    <dd>
                      <ul className="tool-names" aria-label={c.envVars}>
                        {Object.entries(selection.row.env).map(([envKey, envVal]) => {
                          const shown = Boolean(revealedEnv[envKey]);
                          return (
                            <li key={envKey} style={{ display: "flex", alignItems: "center", gap: 8 }}>
                              <span className="mono">{envKey}=</span>
                              <span className="mono">{shown ? envVal : "••••••••"}</span>
                              <button
                                type="button"
                                className="icon-button sm"
                                aria-label={shown ? c.hideValue : c.showValue}
                                title={shown ? c.hideValue : c.showValue}
                                onClick={() => setRevealedEnv(prev => ({ ...prev, [envKey]: !shown }))}
                              >
                                {shown ? <EyeOff size={14} aria-hidden="true" /> : <Eye size={14} aria-hidden="true" />}
                              </button>
                            </li>
                          );
                        })}
                      </ul>
                    </dd>
                  </div>
                )}
              </dl>

              <div className="code-box" style={{ margin: 0 }}>
                <div className="code-tabs">
                  <span style={{ fontSize: "12px", color: "var(--text-2)", padding: "4px 6px" }}>{c.clientSnippets}</span>
                  <button
                    type="button"
                    className="icon-button sm copy-snip"
                    aria-label={c.copySnippet}
                    onClick={() => {
                      const snippet = JSON.stringify({
                        mcpServers: {
                          [selection.row.id]: {
                            url: `${origin}/mcp/${encodeURIComponent(selection.row.id)}`,
                            headers: { Authorization: "Bearer $OPENLYNX_CLIENT_KEY" },
                          },
                        },
                      }, null, 2);
                      navigator.clipboard?.writeText(snippet).then(() => notify(c.snippetCopied)).catch(() => {});
                    }}
                  >
                    <CopyIcon />
                  </button>
                </div>
                <pre>{JSON.stringify({
                  mcpServers: {
                    [selection.row.id]: {
                      url: `${origin}/mcp/${encodeURIComponent(selection.row.id)}`,
                      headers: { Authorization: "Bearer $OPENLYNX_CLIENT_KEY" },
                    },
                  },
                }, null, 2)}</pre>
              </div>

              <div className="form-actions">
                <button type="button" className="button" onClick={() => open({ mode: "edit", row: selection.row })}>{c.edit}</button>
                <button type="button" className="button danger" onClick={() => open({ mode: "delete", row: selection.row, fromDetail: true })}>{c.remove}</button>
              </div>
            </>
          )}

          {selection.mode === "delete" && (
            <>
              <strong className="mono">{selection.row.id}</strong>
              <p style={{ color: "var(--text-2)" }}>{c.deleteNote}</p>
              <div className="form-actions">
                <button
                  type="button"
                  className="button danger"
                  disabled={busy}
                  onClick={() => void write(() => deleteResource("mcps", selection.row.id))}
                >
                  {c.remove}
                </button>
                <button
                  type="button"
                  className="button"
                  disabled={busy}
                  onClick={() => selection.fromDetail ? open({ mode: "detail", row: selection.row }) : open(null)}
                >
                  {c.cancel}
                </button>
              </div>
            </>
          )}

          {error && !formHandlesError && <p role="alert" className="form-error">{error}</p>}
        </Dialog>
      )}
    </section>
  );
}
