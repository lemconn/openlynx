import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, ExternalLink, Grid2X2, Plus, Search } from "lucide-react";
import {
  catalogKey,
  deleteResource,
  getCatalog,
  listResources,
  saveResource,
  type Resource,
} from "@/shared/api";
import {
  isGeneratedCustomId,
  providerOptions,
  viewResource,
  type ProviderOption,
} from "@/shared/catalog";
import type { Copy } from "@/shared/i18n";
import { optimisticCreateResource } from "@/shared/resource-mutations";
import { AddModels, type SelectedModelItem } from "@/modules/models/add-models";
import { ModelSectionTabs } from "@/modules/models/model-section-tabs";
import { Dialog, type DialogLayout } from "@/ui/dialog";
import { ProviderTile } from "@/ui/provider-logo";
import { QueryError } from "@/ui/query-error";
import { useToast } from "@/ui/toast-context";
import { AddProvider } from "./add-provider";
import { ProviderCards } from "./provider-cards";
import { ProviderForm } from "./provider-form";
import { ProviderKeyForm } from "./provider-key-form";

type ProviderSelection =
  | { mode: "create" }
  | { mode: "createProvider" }
  | { mode: "addModels"; providerId?: string }
  | { mode: "connect"; provider: ProviderOption; fromCatalog?: boolean }
  | { mode: "detail" | "edit"; row: Resource }
  | { mode: "delete"; row: Resource; fromDetail?: boolean };

export function ProvidersPage({ c }: { c: Copy }) {
  const [search, setSearch] = useState("");
  const [selection, select] = useState<ProviderSelection | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [namePreview, setNamePreview] = useState("");

  const client = useQueryClient();
  const notify = useToast();
  const list = useQuery({
    queryKey: ["console", "list", "providers"],
    queryFn: ({ signal }) => listResources("providers", signal),
  });
  const catalog = useQuery({
    queryKey: catalogKey,
    queryFn: ({ signal }) => getCatalog(signal),
  });
  const relatedModels = useQuery({
    queryKey: ["console", "list", "models"],
    queryFn: ({ signal }) => listResources("models", signal),
  });

  const credentials = list.data ?? [];
  const models = relatedModels.data ?? [];
  const providers = providerOptions(catalog.data ?? [], credentials, models);
  const term = search.trim().toLowerCase();

  const row = selection && "row" in selection ? selection.row : undefined;
  const detail = row && viewResource("providers", row, providers, c);
  const selectedProviderCatalog = row ? providers.find(p => p.id === row.id)?.catalog : undefined;
  const customProviderForm = selection?.mode === "createProvider"
    || (selection?.mode === "edit" && !selectedProviderCatalog);
  const addProviderDialog = selection?.mode === "create" || selection?.mode === "createProvider";

  const ready = list.data !== undefined && relatedModels.data !== undefined;
  const failed = [list, relatedModels].find(query => query.isError);

  function open(next: ProviderSelection | null) {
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
    : selection?.mode === "connect"
      || selection?.mode === "delete"
      || (selection?.mode === "edit" && !customProviderForm)
      ? "compact"
      : "default";

  const formHandlesError = Boolean(
    selection && (
      selection.mode === "addModels"
      || selection.mode === "connect"
      || selection.mode === "create"
      || selection.mode === "createProvider"
      || selection.mode === "edit"
    ),
  );

  return (
    <section className="page-wrap">
      <header className="page-heading">
        <div>
          <h1>{c.providers}</h1>
          <p>{c.providersIntro}</p>
        </div>
        <div className="actions">
          <button type="button" className="button" disabled={!ready || busy} onClick={() => open({ mode: "addModels" })}>
            <Grid2X2 aria-hidden="true" />{c.addModels}
          </button>
          <button
            type="button"
            className="button primary"
            disabled={!ready || busy}
            onClick={() => open({ mode: "create" })}
          >
            <Plus />{c.addProvider}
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
      </div>

      {error && !selection && <p role="alert" className="form-error" style={{ marginBottom: 14 }}>{error}</p>}
      {catalog.isError && <QueryError error={catalog.error} retry={() => void catalog.refetch()} c={c} />}

      {failed?.error ? (
        <QueryError error={failed.error} retry={() => void failed.refetch()} c={c} />
      ) : !ready || (!providers.length && catalog.isPending) ? (
        <p className="loading" role="status">{c.loading}</p>
      ) : (
        <ProviderCards
          providers={providers}
          term={term}
          c={c}
          onConnect={provider => open({ mode: "connect", provider })}
          onBrowse={providerId => open({ mode: "addModels", providerId })}
          onManage={targetRow => open({ mode: "detail", row: targetRow })}
        />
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
            selection.mode === "createProvider" || selection.mode === "create" ? c.addProvider :
            customProviderForm && detail ? c.editProvider(detail.title) :
            detail?.title ?? c.providers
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
                  endpointMode={selection.provider.catalog?.endpoint_mode}
                  endpointPlaceholder={selection.provider.catalog?.base_url_placeholder}
                  error={error}
                  cancelLabel={selection.fromCatalog ? c.backToCatalog : undefined}
                  onSave={input => void connectProvider(selection.provider.id, input, false)}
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
              onCustom={body => void write(() => optimisticCreateResource(client, "models", body), c.saved)}
            />
          )}

          {addProviderDialog && (
            <AddProvider
              providers={providers}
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

          {selection.mode === "edit" && (
            <ProviderForm
              row={row}
              providers={providers}
              busy={busy}
              error={error}
              c={c}
              cancel={() => open(null)}
              onNamePreview={customProviderForm ? setNamePreview : undefined}
              onSave={body => void write(() => saveResource("providers", row?.id, body), c.saved)}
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
                        <ul className="model-names" aria-label={name} tabIndex={0}>
                          {value.map(item => <li key={item}>{item}</li>)}
                        </ul>
                      ) : value}
                    </dd>
                  </div>
                ))}
              </dl>

              {selectedProviderCatalog?.doc && (
                <a className="doc-link" href={selectedProviderCatalog.doc} target="_blank" rel="noreferrer">
                  {c.documentation}<ExternalLink size={12} aria-hidden="true" />
                </a>
              )}

              <div className="form-actions">
                <button type="button" className="button primary" onClick={() => open({ mode: "addModels", providerId: selection.row.id })}>
                  <Plus />{c.addModels}
                </button>
                <button type="button" className="button" onClick={() => open({ mode: "edit", row: selection.row })}>{c.edit}</button>
                <button type="button" className="button danger" onClick={() => open({ mode: "delete", row: selection.row, fromDetail: true })}>{c.remove}</button>
              </div>
            </>
          )}

          {selection.mode === "delete" && (
            <>
              <strong className="mono">
                {row?.api_base && !isGeneratedCustomId(selection.row.id) && row.name?.trim()
                  ? `${row.name} (${selection.row.id})`
                  : selection.row.id}
              </strong>
              <p style={{ color: "var(--text-2)" }}>{c.deleteNote}</p>
              <div className="form-actions">
                <button
                  type="button"
                  className="button danger"
                  disabled={busy}
                  onClick={() => void write(() => deleteResource("providers", selection.row.id))}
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
