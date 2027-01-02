import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, ChevronRight, Copy as CopyIcon, KeyRound, Plus, Search } from "lucide-react";
import { deleteResource, listResources, saveResource, type Resource } from "@/shared/api";
import { copyClientKey } from "./copy-key";
import { viewResource } from "@/shared/catalog";
import type { Copy } from "@/shared/i18n";
import { Dialog, type DialogLayout } from "@/ui/dialog";
import { QueryError } from "@/ui/query-error";
import { useToast } from "@/ui/toast-context";
import { KeyForm } from "./key-form";

type KeySelection =
  | { mode: "create" }
  | { mode: "detail" | "edit" | "rotate"; row: Resource }
  | { mode: "delete"; row: Resource; fromDetail?: boolean }
  | { mode: "copy"; row: Resource; secret: string };

export function KeysSection({ c }: { c: Copy }) {
  const [search, setSearch] = useState("");
  const [selection, select] = useState<KeySelection | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [copied, setCopied] = useState<string | null>(null);
  const activeCopy = useRef<AbortController | null>(null);

  useEffect(() => () => activeCopy.current?.abort(), []);
  useEffect(() => {
    if (copied === null) return;
    const timer = window.setTimeout(() => setCopied(null), 2000);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const client = useQueryClient();
  const notify = useToast();
  const list = useQuery({ queryKey: ["console", "list", "keys"], queryFn: ({ signal }) => listResources("keys", signal) });

  const rows = list.data ?? [];
  const term = search.trim().toLowerCase();
  const entries = rows
    .map(row => ({ row, view: viewResource("keys", row, [], c) }))
    .filter(({ row, view }) => !term || [row.id, view.title, ...view.columns].flat().some(value => value.toLowerCase().includes(term)));

  const row = selection && "row" in selection ? selection.row : undefined;
  const detail = row && viewResource("keys", row, [], c);

  function open(next: KeySelection | null) {
    activeCopy.current?.abort();
    setError("");
    select(next);
  }

  async function copyKey(targetRow: Resource) {
    activeCopy.current?.abort();
    const request = new AbortController();
    activeCopy.current = request;
    setCopied(null);
    setError("");
    try {
      const manual = await copyClientKey(targetRow.id, request.signal);
      if (request.signal.aborted) return;
      if (manual === undefined) {
        setCopied(targetRow.id);
        notify(c.copied);
      } else {
        select({ mode: "copy", row: targetRow, secret: manual });
      }
    } catch (cause) {
      if (!request.signal.aborted) setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      if (activeCopy.current === request) activeCopy.current = null;
    }
  }

  async function write(operation: () => Promise<Resource | void>, toastMessage?: string) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await operation();
      setCopied(null);
      select(null);
      if (toastMessage) notify(toastMessage);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
      void client.invalidateQueries({ queryKey: ["console"] });
    }
  }

  const dialogLayout: DialogLayout =
    selection?.mode === "delete"
      || selection?.mode === "rotate"
      || selection?.mode === "copy"
      || selection?.mode === "create"
      || selection?.mode === "edit"
      || selection?.mode === "detail"
      ? "compact"
      : "default";

  const formHandlesError = Boolean(selection && (selection.mode === "create" || selection.mode === "edit"));

  return (
    <section id="keys" className="card settings-card" aria-labelledby="keys-heading">
      <div className="card-head">
        <h2 id="keys-heading">{c.keys}</h2>
        <button
          type="button"
          className="button primary sm"
          disabled={list.data === undefined || busy}
          onClick={() => open({ mode: "create" })}
        >
          <Plus />{c.addKey}
        </button>
      </div>

      <div className="card-body settings-keys-body">
        <p className="settings-desc">{c.keysIntro}</p>

        {rows.length > 5 && (
          <label className="list-search settings-keys-search">
            <Search />
            <input
              type="search"
              aria-label={c.searchEntries}
              placeholder={c.searchEntries}
              value={search}
              onChange={e => setSearch(e.target.value)}
            />
          </label>
        )}

        {error && !selection && <p role="alert" className="form-error">{error}</p>}

        {list.isError ? (
          <QueryError error={list.error} retry={() => void list.refetch()} c={c} />
        ) : list.data === undefined ? (
          <p className="loading" role="status">{c.loading}</p>
        ) : entries.length ? (
          <div className="table-scroll settings-keys-table">
            <table>
              <thead>
                <tr>
                  <th>{c.keyId}</th>
                  <th className="optional-col">{c.keyAccess}</th>
                  <th>{c.clientKey}</th>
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
                        <span className="tile" aria-hidden="true"><KeyRound /></span>
                        <span>
                          <strong className="mono">{view.title}</strong>
                          {view.subtitle && <small>{view.subtitle}</small>}
                        </span>
                      </button>
                    </td>
                    <td className="optional-col">
                      <span className="chip">{view.columns[0]}</span>
                    </td>
                    <td>
                      <div className="client-key-cell">
                        <span className="key-mask" aria-label={c.hidden}>••••••••</span>
                        <button
                          type="button"
                          className="button sm"
                          onClick={e => { e.stopPropagation(); void copyKey(itemRow); }}
                        >
                          {copied === itemRow.id ? <Check /> : <CopyIcon />}
                          <span aria-live="polite">{copied === itemRow.id ? c.copied : c.copyKey}</span>
                        </button>
                      </div>
                    </td>
                    <td><ChevronRight aria-hidden="true" /></td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        ) : (
          <div className="feedback">
            <KeyRound />
            <strong>{term ? c.noResults : c.noResources}</strong>
            {term && (
              <button type="button" className="button sm" onClick={() => setSearch("")}>
                {c.clearSearch}
              </button>
            )}
          </div>
        )}
      </div>

      {selection && (
        <Dialog
          key={dialogLayout}
          layout={dialogLayout}
          title={
            selection.mode === "delete" ? c.confirmDelete :
            selection.mode === "rotate" ? c.rotateTitle :
            selection.mode === "copy" ? c.copyKey :
            selection.mode === "create" ? c.addKey :
            detail?.title ?? c.keys
          }
          closeLabel={c.close}
          busy={busy}
          onClose={() => open(null)}
        >
          {selection.mode === "copy" && (
            <>
              <strong className="mono">{selection.row.id}</strong>
              <p style={{ color: "var(--text-2)" }}>{c.manualKey}</p>
              <output aria-label={c.clientKey} className="key-secret" tabIndex={0}>{selection.secret}</output>
              <div className="form-actions">
                <button type="button" className="button primary" onClick={() => open(null)}>{c.done}</button>
              </div>
            </>
          )}

          {(selection.mode === "create" || selection.mode === "edit") && (
            <KeyForm
              row={row}
              busy={busy}
              error={error}
              c={c}
              cancel={() => open(null)}
              onSave={body => void write(() => saveResource("keys", row?.id, body), c.saved)}
            />
          )}

          {selection.mode === "detail" && detail && (
            <>
              <dl>
                {detail.details.map(([name, value]) => (
                  <div key={name}>
                    <dt>{name}</dt>
                    <dd>{value}</dd>
                  </div>
                ))}
              </dl>
              <div className="form-actions">
                <button type="button" className="button" onClick={() => open({ mode: "edit", row: selection.row })}>{c.edit}</button>
                <button type="button" className="button" onClick={() => open({ mode: "rotate", row: selection.row })}>{c.rotate}</button>
                <button type="button" className="button danger" onClick={() => open({ mode: "delete", row: selection.row, fromDetail: true })}>{c.remove}</button>
              </div>
            </>
          )}

          {(selection.mode === "delete" || selection.mode === "rotate") && (
            <>
              <strong className="mono">{selection.row.id}</strong>
              <p style={{ color: "var(--text-2)" }}>{selection.mode === "delete" ? c.deleteNote : c.rotateHint}</p>
              <div className="form-actions">
                <button
                  type="button"
                  className="button danger"
                  disabled={busy}
                  onClick={() => void write(() =>
                    selection.mode === "delete"
                      ? deleteResource("keys", selection.row.id)
                      : saveResource("keys", selection.row.id, { id: selection.row.id, rotate: true }),
                  )}
                >
                  {selection.mode === "delete" ? c.remove : c.rotate}
                </button>
                <button
                  type="button"
                  className="button"
                  disabled={busy}
                  onClick={() =>
                    selection.mode === "delete" && !selection.fromDetail
                      ? open(null)
                      : open({ mode: "detail", row: selection.row })
                  }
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
