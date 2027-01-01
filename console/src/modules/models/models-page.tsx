import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Check,
  ChevronRight,
  Copy as CopyIcon,
  ExternalLink,
  Grid2X2,
  Pencil,
  Plus,
  Search,
  Trash2,
} from "lucide-react";
import {
  catalogKey,
  deleteResource,
  getCatalog,
  listResources,
  saveResource,
  type ModelWorkload,
  type Resource,
} from "@/shared/api";
import {
  isCustomProvider,
  modelName,
  providerOptions,
  resolveModelRowSpec,
  resolveModelWorkload,
  viewResource,
  type ProviderOption,
} from "@/shared/catalog";
import type { Copy } from "@/shared/i18n";
import { optimisticCreateResource } from "@/shared/resource-mutations";
import { AddProvider } from "@/modules/providers/add-provider";
import { ProviderKeyForm } from "@/modules/providers/provider-key-form";
import { Dialog, type DialogLayout } from "@/ui/dialog";
import { LlmSnippetBox } from "@/ui/llm-snippet";
import { ProviderTile } from "@/ui/provider-logo";
import { QueryError } from "@/ui/query-error";
import { useToast } from "@/ui/toast-context";
import { AddModels, type SelectedModelItem } from "./add-models";
import { ModelForm } from "./model-form";
import { ModelSectionTabs } from "./model-section-tabs";

type ModelSelection =
  | { mode: "addModels"; providerId?: string }
  | { mode: "createProvider" }
  | { mode: "connect"; provider: ProviderOption }
  | { mode: "detail" | "edit"; row: Resource }
  | { mode: "delete"; row: Resource; fromDetail?: boolean };

export function ModelsPage({ c }: { c: Copy }) {
  const [search, setSearch] = useState("");
  const [workloadFilter, setWorkloadFilter] = useState<"all" | ModelWorkload>("all");
  const [selection, select] = useState<ModelSelection | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [namePreview, setNamePreview] = useState("");
  const [copiedModel, setCopiedModel] = useState<string | null>(null);

  useEffect(() => {
    if (copiedModel === null) return;
    const timer = window.setTimeout(() => setCopiedModel(null), 2000);
    return () => window.clearTimeout(timer);
  }, [copiedModel]);

  const client = useQueryClient();
  const notify = useToast();
  const list = useQuery({
    queryKey: ["console", "list", "models"],
    queryFn: ({ signal }) => listResources("models", signal),
  });
  const catalog = useQuery({
    queryKey: catalogKey,
    queryFn: ({ signal }) => getCatalog(signal),
  });
  const relatedProviders = useQuery({
    queryKey: ["console", "list", "providers"],
    queryFn: ({ signal }) => listResources("providers", signal),
  });

  const models = list.data ?? [];
  const credentials = relatedProviders.data ?? [];
  const providers = providerOptions(catalog.data ?? [], credentials, models);
  const term = search.trim().toLowerCase();

  const modelSearchEntries = models.map(row => {
    const view = viewResource("models", row, providers, c);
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
  });

  const workloadCounts = {
    all: modelSearchEntries.length,
    chat: modelSearchEntries.filter(entry => entry.workload === "chat").length,
    embedding: modelSearchEntries.filter(entry => entry.workload === "embedding").length,
    decision: modelSearchEntries.filter(entry => entry.workload === "decision").length,
  };
  const filteredModels = workloadFilter === "all"
    ? modelSearchEntries
    : modelSearchEntries.filter(entry => entry.workload === workloadFilter);

  const row = selection && "row" in selection ? selection.row : undefined;
  const detail = row && viewResource("models", row, providers, c);
  const ready = list.data !== undefined && relatedProviders.data !== undefined;
  const failed = [list, relatedProviders].find(query => query.isError);
  const origin = import.meta.env.DEV ? import.meta.env.DEV_GATEWAY_ORIGIN : window.location.origin;

  function open(next: ModelSelection | null) {
    setError("");
    setNamePreview("");
    select(next);
  }

  async function write(operation: () => Promise<Resource | void>, toastMessage?: string, closeOnSave = true) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await operation();
      if (closeOnSave) select(null);
      if (toastMessage) notify(toastMessage);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
      void client.invalidateQueries({ queryKey: ["console"] });
    }
  }

  function addProvider(body: object) {
    return write(async () => {
      const provider = await optimisticCreateResource(client, "providers", body);
      open({ mode: "addModels", providerId: provider.id });
    }, c.saved, false);
  }

  function connectProvider(id: string, input: { api_key: string; api_base?: string }, closeOnSave = false) {
    const body: Record<string, unknown> = { id, api_key: input.api_key };
    if (input.api_base) body.api_base = input.api_base;
    return write(
      () => optimisticCreateResource(client, "providers", body),
      closeOnSave ? c.keySaved : undefined,
      closeOnSave,
    );
  }

  async function batchAddModels(items: SelectedModelItem[]) {
    if (!items.length) return;
    await write(async () => {
      for (const item of items) {
        const body: Record<string, unknown> = { id: item.id };
        if (item.alias) body.alias = item.alias;
        if (item.type) body.type = item.type;
        await optimisticCreateResource(client, "models", body);
      }
    }, c.saved);
  }

  const dialogLayout: DialogLayout = selection?.mode === "addModels"
    ? "picker"
    : selection?.mode === "connect" || selection?.mode === "delete"
      ? "compact"
      : "default";

  const formHandlesError = Boolean(
    selection && (selection.mode === "addModels" || selection.mode === "connect" || selection.mode === "createProvider" || selection.mode === "edit"),
  );

  return (
    <section className="page-wrap">
      <header className="page-heading">
        <div>
          <h1>{c.models}</h1>
          <p>{c.modelsIntro}</p>
        </div>
        <div className="actions">
          <button
            type="button"
            className="button primary"
            disabled={!ready || busy}
            onClick={() => open({ mode: "addModels" })}
          >
            <Plus />{c.addModels}
          </button>
        </div>
      </header>

      <ModelSectionTabs modelsCount={models.length} providersCount={providers.length} c={c} />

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
      </div>

      {error && !selection && <p role="alert" className="form-error" style={{ marginBottom: 14 }}>{error}</p>}
      {catalog.isError && <QueryError error={catalog.error} retry={() => void catalog.refetch()} c={c} />}

      {failed?.error ? (
        <QueryError error={failed.error} retry={() => void failed.refetch()} c={c} />
      ) : !ready ? (
        <p className="loading" role="status">{c.loading}</p>
      ) : filteredModels.length > 0 ? (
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
                            provider={isCustom ? "openlynx" : (providerInfo && isCustomProvider(providerInfo) ? providerName : ns)}
                            kind={isCustom || (providerInfo && isCustomProvider(providerInfo)) ? "custom" : "model"}
                            size="sm"
                          />
                          <span className="provider-cell-name">{isCustom ? c.custom : providerName}</span>
                          {!isCustom && !credential && providerInfo?.catalog && (
                            <button
                              type="button"
                              className="chip warn chip-action"
                              onClick={e => { e.stopPropagation(); open({ mode: "connect", provider: providerInfo }); }}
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
          <div className="feedback">
            <Grid2X2 />
            <strong>{term || workloadFilter !== "all" ? c.noResults : c.noResources}</strong>
            {term || workloadFilter !== "all" ? (
              <button
                type="button"
                className="button sm"
                onClick={() => {
                  setSearch("");
                  setWorkloadFilter("all");
                }}
              >
                {workloadFilter !== "all" ? c.resetFilters : c.clearSearch}
              </button>
            ) : (
              <button type="button" className="button primary sm" onClick={() => open({ mode: "addModels" })}>
                <Plus />{c.addModels}
              </button>
            )}
          </div>
        </div>
      )}

      {selection && (
        <Dialog
          key={dialogLayout}
          layout={dialogLayout}
          icon={
            selection.mode === "connect"
              ? <ProviderTile provider={selection.provider.id} />
              : selection.mode === "createProvider" && Boolean(namePreview)
                ? <ProviderTile provider={namePreview} kind="custom" />
                : undefined
          }
          title={
            selection.mode === "connect" ? c.connectTitle(selection.provider.name) :
            selection.mode === "addModels" ? c.addModels :
            selection.mode === "delete" ? c.confirmDelete :
            selection.mode === "createProvider" ? c.addProvider :
            detail?.title ?? c.models
          }
          closeLabel={c.close}
          busy={busy}
          onClose={() => open(null)}
        >
          {selection.mode === "connect" && (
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
                endpointMode={selection.provider.catalog?.endpoint_mode}
                endpointPlaceholder={selection.provider.catalog?.base_url_placeholder}
                error={error}
                onSave={input => void connectProvider(selection.provider.id, input, true)}
                onCancel={() => open(null)}
              />
            </>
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
              onCustom={body => void write(() => optimisticCreateResource(client, "models", body), c.saved)}
            />
          )}

          {selection.mode === "createProvider" && (
            <AddProvider
              providers={providers}
              initialTab="custom"
              busy={busy}
              error={error}
              c={c}
              onSelectBuiltin={provider => open({ mode: "connect", provider })}
              onSaveCustom={addProvider}
              onNamePreview={setNamePreview}
              onCancel={() => open(null)}
              onClearError={() => setError("")}
            />
          )}

          {selection.mode === "edit" && (
            <ModelForm
              row={row}
              providers={providers}
              models={models}
              busy={busy}
              error={error}
              c={c}
              cancel={() => open(null)}
              onSave={body => void write(() => saveResource("models", row?.id, body), c.saved)}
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

              <LlmSnippetBox
                origin={origin}
                model={detail.title}
                workload={resolveModelWorkload(selection.row, providers)}
                c={c}
                tabs={["cURL", "Python"]}
              />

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
                  onClick={() => void write(() => deleteResource("models", selection.row.id))}
                >
                  {c.remove}
                </button>
                <button
                  type="button"
                  className="button"
                  disabled={busy}
                  onClick={() =>
                    !selection.fromDetail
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
