import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Building2, Check, ChevronRight, Copy as CopyIcon, ExternalLink, Eye, EyeOff, Grid2X2, KeyRound, Pencil, Plug, Plus, Search, Trash2,
} from "lucide-react";
import { NavLink } from "react-router-dom";
import {
  catalogKey, deleteResource, getCatalog, getKeySecret, listResources, saveResource,
  type ModelWorkload, type Resource, type ResourceKind,
} from "./api";
import type { Copy } from "./copy";
import { AddModels, type SelectedModelItem } from "./add-models";
import { AddProvider } from "./add-provider";
import { Dialog, type DialogLayout } from "./dialog";
import { LlmSnippetBox } from "./llm-snippet";
import { ProviderCards } from "./provider-cards";
import { ProviderKeyForm } from "./provider-key-form";
import { ProviderTile } from "./provider-logo";
import { QueryError } from "./request-logs";
import {
  modelName, providerOptions, resolveModelRowSpec, resolveModelWorkload, viewResource, type ProviderOption,
} from "./resource-fields";
import { ResourceForm } from "./resource-form";
import { useToast } from "./toast-context";

type Selection =
  | { mode: "create" }
  | { mode: "createProvider" }
  | { mode: "addModels"; providerId?: string }
  | { mode: "connect"; provider: ProviderOption; fromModels?: boolean; fromCatalog?: boolean }
  | { mode: "detail" | "edit" | "rotate"; row: Resource }
  | { mode: "delete"; row: Resource; fromDetail?: boolean }
  | { mode: "copy"; row: Resource; secret: string };

async function copyClientKey(id: string, signal: AbortSignal) {
  const contents = getKeySecret(id, signal).then(key => new Blob([key], { type: "text/plain" }));
  try {
    const clipboard = navigator.clipboard;
    if (typeof clipboard?.write === "function" && typeof ClipboardItem !== "undefined") {
      // Start the write during the click so browsers retain user activation while the key loads.
      await Promise.all([contents, clipboard.write([new ClipboardItem({ "text/plain": contents })])]);
    } else {
      const key = await (await contents).text();
      signal.throwIfAborted();
      await clipboard.writeText(key);
    }
  } catch {
    return (await contents).text();
  }
}

export function Resources({ kind, c }: {
  kind: ResourceKind; c: Copy;
}) {
  const [search, setSearch] = useState("");
  const [workloadFilter, setWorkloadFilter] = useState<"all" | ModelWorkload>("all");
  const [selection, select] = useState<Selection | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [namePreview, setNamePreview] = useState("");
  const activeCopy = useRef<AbortController | null>(null);
  useEffect(() => () => activeCopy.current?.abort(), []);
  const [copied, setCopied] = useState<string | null>(null);
  const [copiedModel, setCopiedModel] = useState<string | null>(null);
  const [revealedEnv, setRevealedEnv] = useState<Record<string, boolean>>({});
  useEffect(() => {
    if (copied === null) return;
    const timer = window.setTimeout(() => setCopied(null), 2000);
    return () => window.clearTimeout(timer);
  }, [copied]);
  useEffect(() => {
    if (copiedModel === null) return;
    const timer = window.setTimeout(() => setCopiedModel(null), 2000);
    return () => window.clearTimeout(timer);
  }, [copiedModel]);

  const client = useQueryClient();
  const notify = useToast();
  const list = useQuery({ queryKey: ["console", "list", kind], queryFn: ({ signal }) => listResources(kind, signal) });
  const modelSection = kind === "models" || kind === "providers";
  const catalog = useQuery({ queryKey: catalogKey, queryFn: ({ signal }) => getCatalog(signal), enabled: modelSection });
  const relatedKind = kind === "providers" ? "models" : "providers";
  const related = useQuery({
    queryKey: ["console", "list", relatedKind],
    queryFn: ({ signal }) => listResources(relatedKind, signal),
    enabled: modelSection,
  });

  const config = {
    models: { title: c.models, description: c.modelsIntro, add: c.addModels, icon: Grid2X2, headers: [c.publicName, c.source, c.upstreamEndpoint] },
    providers: { title: c.providers, description: c.providersIntro, add: c.addProvider, icon: Building2, headers: [c.provider, c.upstreamKey, c.availableModels] },
    mcps: { title: c.mcpServers, description: c.mcpIntro, add: c.addServer, icon: Plug, headers: [c.server, c.allowedTools, c.upstreamTarget] },
    keys: { title: c.keys, description: c.keysIntro, add: c.addKey, icon: KeyRound, headers: [c.keyId, c.keyAccess, c.clientKey] },
  }[kind];

  const rows = list.data ?? [];
  const models = kind === "models" ? rows : related.data ?? [];
  const credentials = kind === "providers" ? rows : related.data ?? [];
  const providers = modelSection ? providerOptions(catalog.data ?? [], credentials, models) : [];
  const term = search.trim().toLowerCase();
  const modelSearchEntries = kind === "models"
    ? rows.map(row => {
      const view = viewResource(kind, row, providers, c);
      const workload = resolveModelWorkload(row, providers);
      const spec = resolveModelRowSpec(row, providers, c);
      const ns = modelName(row.id).provider;
      const providerName = providers.find(p => p.id === ns)?.name ?? ns;
      return { row, view, workload, spec, providerName };
    }).filter(({ row, view, workload, spec, providerName }) => {
      if (!term) return true;
      const specTokens = spec.kind === "endpoint" ? [spec.url] : spec.tags.map(t => t.label);
      return [row.id, row.alias ?? "", view.title, providerName, workload, ...view.columns, ...specTokens]
        .flat()
        .some(value => value.toLowerCase().includes(term));
    })
    : [];
  const workloadCounts = {
    all: modelSearchEntries.length,
    chat: modelSearchEntries.filter(entry => entry.workload === "chat").length,
    embedding: modelSearchEntries.filter(entry => entry.workload === "embedding").length,
    decision: modelSearchEntries.filter(entry => entry.workload === "decision").length,
  };
  const filteredModels = workloadFilter === "all"
    ? modelSearchEntries
    : modelSearchEntries.filter(entry => entry.workload === workloadFilter);
  const entries = kind === "providers" || kind === "models" ? [] : rows
    .map(row => ({ row, view: viewResource(kind, row, providers, c) }))
    .filter(({ row, view }) => !term || [row.id, row.alias ?? "", view.title, ...view.columns].flat().some(value => value.toLowerCase().includes(term)));
  const row = selection && "row" in selection ? selection.row : undefined;
  const detail = row && viewResource(kind, row, providers, c);
  const customProviderForm = selection?.mode === "createProvider"
    || (kind === "providers" && selection?.mode === "edit" && Boolean(row?.api_base));
  const addProviderDialog = kind === "providers" && (selection?.mode === "create" || selection?.mode === "createProvider");
  const queries = modelSection ? [list, related] : [list];
  const ready = queries.every(query => query.data !== undefined);
  const failed = queries.find(query => query.isError);
  const origin = import.meta.env.DEV ? import.meta.env.DEV_GATEWAY_ORIGIN : window.location.origin;

  function open(next: Selection | null) {
    activeCopy.current?.abort();
    setError("");
    setNamePreview("");
    setRevealedEnv({});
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

  async function write(operation: () => Promise<Resource | void>, toastMessage?: string, closeOnSave = true) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await operation();
      setCopied(null);
      if (closeOnSave) select(null);
      if (toastMessage) notify(toastMessage);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
      void client.invalidateQueries({ queryKey: ["console"] });
    }
  }

  async function createResource(targetKind: "providers" | "models", body: object) {
    const added = await saveResource(targetKind, undefined, body);
    const queryKey = ["console", "list", targetKind];
    await client.cancelQueries({ queryKey, exact: true });
    client.setQueryData<Resource[]>(queryKey, current => [...(current ?? []).filter(r => r.id !== added.id), added]);
    return added;
  }

  function addProvider(body: object) {
    return write(async () => {
      const provider = await createResource("providers", body);
      open({ mode: "addModels", providerId: provider.id });
    }, c.saved, false);
  }

  function connectProvider(id: string, api_key: string, closeOnSave = false) {
    return write(() => createResource("providers", { id, api_key }), closeOnSave ? c.keySaved : undefined, closeOnSave);
  }

  async function batchAddModels(items: SelectedModelItem[]) {
    if (!items.length) return;
    await write(async () => {
      for (const item of items) {
        const body: Record<string, unknown> = { id: item.id };
        if (item.alias) body.alias = item.alias;
        if (item.type) body.type = item.type;
        await createResource("models", body);
      }
    }, c.saved);
  }

  function renderIcon(itemRow: Resource) {
    if (kind === "mcps") {
      return <ProviderTile provider={`${itemRow.id} ${itemRow.url ?? ""}`} kind="mcp" />;
    }
    return <span className="tile" aria-hidden="true"><KeyRound /></span>;
  }

  const dialogLayout: DialogLayout = selection?.mode === "addModels"
    ? "picker"
    : selection?.mode === "connect"
      || selection?.mode === "delete"
      || selection?.mode === "rotate"
      || selection?.mode === "copy"
      || (kind === "keys" && (selection?.mode === "create" || selection?.mode === "edit" || selection?.mode === "detail"))
      || (kind === "providers" && selection?.mode === "edit" && !customProviderForm)
      ? "compact"
      : "default";

  const formHandlesError = Boolean(
    selection && (selection.mode === "addModels" || selection.mode === "create" || selection.mode === "createProvider" || selection.mode === "edit"),
  );

  const selectedProviderCatalog = kind === "providers" && row
    ? providers.find(p => p.id === row.id)?.catalog
    : undefined;

  return (
    <section className="page-wrap">
      <header className="page-heading">
        <div>
          <h1>{config.title}</h1>
          <p>{config.description}</p>
        </div>
        <div className="actions">
          {kind === "providers" && (
            <button type="button" className="button" disabled={!ready || busy} onClick={() => open({ mode: "addModels" })}>
              <Grid2X2 aria-hidden="true" />{c.addModels}
            </button>
          )}
          <button
            type="button"
            className="button primary"
            disabled={!ready || busy}
            onClick={() => open({ mode: kind === "models" ? "addModels" : "create" })}
          >
            <Plus />{config.add}
          </button>
        </div>
      </header>

      {modelSection && (
        <nav className="resource-tabs" aria-label={c.modelViews}>
          <NavLink to="/models" end aria-label={c.models}>
            <span>{c.models}</span>
            <span className="tab-count num" aria-hidden="true">{models.length}</span>
          </NavLink>
          <NavLink to="/models/providers" aria-label={c.providers}>
            <span>{c.providers}</span>
            <span className="tab-count num" aria-hidden="true">{providers.length}</span>
          </NavLink>
        </nav>
      )}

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
        {kind === "models" && (
          <div className="filters" role="group" aria-label={c.modelType}>
            {([
              ["all", c.allWorkloads, workloadCounts.all],
              ["chat", c.typeChat, workloadCounts.chat],
              ["embedding", c.typeEmbedding, workloadCounts.embedding],
              ["decision", c.typeDecision, workloadCounts.decision],
            ] as const).map(([id, label, total]) => (
              <button
                key={id}
                type="button"
                aria-label={label}
                aria-pressed={workloadFilter === id}
                onClick={() => setWorkloadFilter(id)}
              >
                <span>{label}</span>
                <span className="tab-count num" aria-hidden="true">{total}</span>
              </button>
            ))}
          </div>
        )}
      </div>

      {error && !selection && <p role="alert" className="form-error" style={{ marginBottom: 14 }}>{error}</p>}
      {modelSection && catalog.isError && <QueryError error={catalog.error} retry={() => void catalog.refetch()} c={c} />}

      {failed?.error ? (
        <QueryError error={failed.error} retry={() => void failed.refetch()} c={c} />
      ) : !ready || (kind === "providers" && !providers.length && catalog.isPending) ? (
        <p className="loading" role="status">{c.loading}</p>
      ) : kind === "providers" ? (
        <ProviderCards
          providers={providers}
          term={term}
          c={c}
          onConnect={provider => open({ mode: "connect", provider })}
          onBrowse={providerId => open({ mode: "addModels", providerId })}
          onManage={targetRow => open({ mode: "detail", row: targetRow })}
        />
      ) : kind === "models" && filteredModels.length > 0 ? (
        <div className="panel">
          <div className="table-scroll">
            <table>
              <thead>
                <tr>
                  <th>{c.publicName}</th>
                  <th className="secondary-col">{c.provider}</th>
                  <th className="secondary-col">{c.modelType}</th>
                  <th className="optional-col">{c.modelSpecs}</th>
                  <th className="actions-col"><span className="visually-hidden">{c.details}</span></th>
                </tr>
              </thead>
              <tbody>
                {filteredModels.map(({ row: itemRow, view, spec, providerName }) => {
                  const { provider: ns, name: upstream } = modelName(itemRow.id);
                  const isCustom = ns === "openlynx";
                  const providerInfo = providers.find(p => p.id === ns);
                  const credential = providerInfo?.credential;
                  const hasAlias = Boolean(itemRow.alias && itemRow.alias !== upstream);
                  return (
                    <tr key={itemRow.id} onClick={() => open({ mode: "detail", row: itemRow })}>
                      <td>
                        <div className="cell-inline">
                          <button
                            type="button"
                            className="target"
                            aria-label={view.title}
                            onClick={e => { e.stopPropagation(); open({ mode: "detail", row: itemRow }); }}
                          >
                            <span>
                              <strong className="mono">{view.title}</strong>
                              {hasAlias && <small>→ {upstream}</small>}
                            </span>
                          </button>
                          <button
                            type="button"
                            className="icon-button sm row-copy"
                            aria-label={c.copyName}
                            title={c.copyName}
                            onClick={e => {
                              e.stopPropagation();
                              navigator.clipboard?.writeText(view.title).then(() => {
                                setCopiedModel(itemRow.id);
                                notify(c.copiedModel);
                              }).catch(() => {});
                            }}
                          >
                            {copiedModel === itemRow.id ? <Check /> : <CopyIcon />}
                          </button>
                        </div>
                      </td>
                      <td className="secondary-col">
                        <div className="provider-cell">
                          <ProviderTile
                            provider={isCustom ? "openlynx" : (credential?.api_base ? providerName : ns)}
                            kind={isCustom || credential?.api_base ? "custom" : "model"}
                            size="sm"
                          />
                          <span className="provider-cell-name">{isCustom ? c.custom : providerName}</span>
                          {!isCustom && !credential && providerInfo?.catalog && (
                            <button
                              type="button"
                              className="chip warn chip-action"
                              onClick={e => { e.stopPropagation(); open({ mode: "connect", provider: providerInfo, fromModels: true }); }}
                            >
                              <i />{c.needsKeyBadge}
                            </button>
                          )}
                        </div>
                      </td>
                      <td className="secondary-col">
                        <span className="chip">{view.columns[0]}</span>
                      </td>
                      <td className="optional-col">
                        {spec.kind === "endpoint" ? (
                          <span className="mono model-endpoint">{spec.url}</span>
                        ) : (
                          <div className="model-tags">
                            {spec.tags.map(tag => (
                              <span key={tag.label} className={tag.mono ? "tag mono" : "tag"}>{tag.label}</span>
                            ))}
                          </div>
                        )}
                      </td>
                      <td className="actions-col">
                        <div className="row-actions">
                          <button
                            type="button"
                            className="icon-button sm row-action"
                            aria-label={c.editItem(view.title)}
                            title={c.edit}
                            onClick={e => { e.stopPropagation(); open({ mode: "edit", row: itemRow }); }}
                          >
                            <Pencil />
                          </button>
                          <button
                            type="button"
                            className="icon-button sm row-action danger"
                            aria-label={c.removeItem(view.title)}
                            title={c.remove}
                            onClick={e => { e.stopPropagation(); open({ mode: "delete", row: itemRow, fromDetail: false }); }}
                          >
                            <Trash2 />
                          </button>
                          <ChevronRight aria-hidden="true" className="row-chevron" />
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </div>
      ) : (
        <div className="panel">
          {entries.length ? (
            <div className="table-scroll">
              <table>
                <thead>
                  <tr>
                    {config.headers.map((header, index) => (
                      <th key={header} className={index === (kind === "keys" ? 1 : 2) ? "optional-col" : undefined}>
                        {header}
                      </th>
                    ))}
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
                          {renderIcon(itemRow)}
                          <span>
                            <strong className="mono">{view.title}</strong>
                            {view.subtitle && <small>{view.subtitle}</small>}
                          </span>
                        </button>
                      </td>
                      <td className={kind === "keys" ? "optional-col" : undefined}>
                        {kind === "mcps" ? (
                          <span className="chip mono">{c.toolsCount.replace("{n}", String(view.columns[0]))}</span>
                        ) : (
                          <span className="chip">{view.columns[0]}</span>
                        )}
                      </td>
                      {kind === "keys" ? (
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
                      ) : (
                        <td className="optional-col">
                          <span className="mono" style={{ color: "var(--text-2)", fontSize: "12.5px" }}>{view.columns[1]}</span>
                        </td>
                      )}
                      <td><ChevronRight aria-hidden="true" /></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : (
            <div className="feedback">
              <config.icon />
              <strong>{term || (kind === "models" && workloadFilter !== "all") ? c.noResults : c.noResources}</strong>
              {term || (kind === "models" && workloadFilter !== "all") ? (
                <button
                  type="button"
                  className="button sm"
                  onClick={() => {
                    setSearch("");
                    setWorkloadFilter("all");
                  }}
                >
                  {kind === "models" && workloadFilter !== "all" ? c.resetFilters : c.clearSearch}
                </button>
              ) : kind === "models" ? (
                <button type="button" className="button primary sm" onClick={() => open({ mode: "addModels" })}>
                  <Plus />{c.addModels}
                </button>
              ) : kind === "mcps" ? (
                <button type="button" className="button primary sm" onClick={() => open({ mode: "create" })}>
                  <Plus />{c.addServer}
                </button>
              ) : null}
            </div>
          )}
        </div>
      )}

      {selection && (
        <Dialog
          key={dialogLayout}
          layout={dialogLayout}
          icon={
            selection.mode === "connect"
              ? <ProviderTile provider={selection.provider.id} />
              : customProviderForm || (addProviderDialog && Boolean(namePreview))
                ? <ProviderTile provider={namePreview || row?.name || row?.id} kind="custom" />
                : undefined
          }
          title={
            selection.mode === "connect" ? c.connectTitle(selection.provider.name) :
            selection.mode === "addModels" ? c.addModels :
            selection.mode === "delete" ? c.confirmDelete :
            selection.mode === "rotate" ? c.rotateTitle :
            selection.mode === "copy" ? c.copyKey :
            selection.mode === "createProvider" ? c.addProvider :
            selection.mode === "create" ? config.add :
            customProviderForm && detail ? c.editProvider(detail.title) :
            detail?.title ?? config.title
          }
          closeLabel={c.close}
          busy={busy}
          onClose={() => open(null)}
        >
          {selection.mode === "connect" && (
            credentials.some(credential => credential.id === selection.provider.id) ? (
              <>
                <p className="saved-provider-key" role="status"><Check aria-hidden="true" />{c.keySaved}</p>
                <footer className="modal-footer">
                  <button type="button" className="button" onClick={() => open(null)}>{c.done}</button>
                  <button type="button" className="button primary" autoFocus onClick={() => open({ mode: "addModels", providerId: selection.provider.id })}>
                    {c.addModels}
                  </button>
                </footer>
              </>
            ) : (
              <>
                {selection.provider.catalog?.doc && (
                  <div className="modal-doc-row">
                    <a className="doc-link" href={selection.provider.catalog.doc} target="_blank" rel="noreferrer">
                      {c.documentation}<ExternalLink size={12} aria-hidden="true" />
                    </a>
                  </div>
                )}
                <ProviderKeyForm
                  c={c}
                  busy={busy}
                  cancelLabel={selection.fromCatalog ? c.backToCatalog : undefined}
                  onSave={key => void connectProvider(selection.provider.id, key, Boolean(selection.fromModels))}
                  onCancel={() => open(selection.fromCatalog ? { mode: "create" } : null)}
                />
              </>
            )
          )}
          {selection.mode === "addModels" && (
            <AddModels
              providers={providers}
              models={models}
              initialProviderId={selection.providerId}
              c={c}
              busy={busy}
              error={error}
              onConnect={connectProvider}
              onAdd={batchAddModels}
              onCancel={() => open(null)}
              onClearError={() => setError("")}
              onAddProvider={() => open({ mode: "createProvider" })}
              onCustom={body => void write(() => createResource("models", body), c.saved)}
            />
          )}
          {addProviderDialog && (
            <AddProvider
              providers={providers}
              models={models}
              initialTab={selection.mode === "createProvider" ? "custom" : "catalog"}
              busy={busy}
              error={error}
              c={c}
              onSelectBuiltin={provider => open({ mode: "connect", provider, fromCatalog: true })}
              onSaveCustom={addProvider}
              onNamePreview={setNamePreview}
              onCancel={() => open(null)}
              onClearError={() => setError("")}
            />
          )}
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

          {((selection.mode === "create" && !addProviderDialog) || selection.mode === "edit") && (
            <ResourceForm
              kind={kind}
              row={row}
              providers={providers}
              models={models}
              busy={busy}
              error={error}
              c={c}
              cancel={() => open(null)}
              onNamePreview={customProviderForm ? setNamePreview : undefined}
              onSave={body => void write(() => saveResource(kind, row?.id, body), c.saved)}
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
                        <ul
                          className={kind === "providers" ? "model-names" : "tool-names"}
                          aria-label={name}
                          tabIndex={kind === "providers" ? 0 : undefined}
                        >
                          {value.map(item => <li key={item}>{item}</li>)}
                        </ul>
                      ) : value}
                    </dd>
                  </div>
                ))}
                {kind === "mcps" && selection.row.env && Object.keys(selection.row.env).length > 0 && (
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

              {selectedProviderCatalog?.doc && (
                <a className="doc-link" href={selectedProviderCatalog.doc} target="_blank" rel="noreferrer">
                  {c.documentation}<ExternalLink size={12} aria-hidden="true" />
                </a>
              )}

              {kind === "models" && (
                <LlmSnippetBox
                  origin={origin}
                  model={detail.title}
                  workload={resolveModelWorkload(selection.row, providers)}
                  c={c}
                  tabs={["cURL", "Python"]}
                />
              )}

              {kind === "mcps" && (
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
              )}

              <div className="form-actions">
                {kind === "providers" && (
                  <button type="button" className="button primary" onClick={() => open({ mode: "addModels", providerId: selection.row.id })}>
                    <Plus />{c.addModels}
                  </button>
                )}
                <button type="button" className="button" onClick={() => open({ mode: "edit", row: selection.row })}>{c.edit}</button>
                {kind === "keys" && (
                  <button type="button" className="button" onClick={() => open({ mode: "rotate", row: selection.row })}>{c.rotate}</button>
                )}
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
                      ? deleteResource(kind, selection.row.id)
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
