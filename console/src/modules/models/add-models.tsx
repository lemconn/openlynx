import { useId, useState } from "react";
import { ExternalLink, Plus, Search } from "lucide-react";
import type { CatalogModel, ModelWorkload, Resource } from "@/shared/api";
import type { Copy } from "@/shared/i18n";
import { ProviderKeyForm } from "@/modules/providers/provider-key-form";
import { ProviderTile } from "@/ui/provider-logo";
import {
  isCustomProvider,
  isGeneratedCustomId,
  modelCapabilitiesList,
  modelName,
  providerLabel,
  providerWorkloads,
  publicModelName,
  type ProviderOption,
} from "@/shared/catalog";
import { ModelForm } from "./model-form";
import { Select } from "@/ui/select";

export interface SelectedModelItem {
  id: string;
  alias?: string;
  type?: ModelWorkload;
}

interface AddModelsProps {
  providers: ProviderOption[];
  models: Resource[];
  initialProviderId?: string;
  busy: boolean;
  error?: string;
  c: Copy;
  onConnect: (id: string, input: { api_key: string; api_base?: string }) => void;
  onAdd: (items: SelectedModelItem[]) => void;
  onCustom: (body: object) => void;
  onAddProvider?: () => void;
  onCancel: () => void;
  onClearError: () => void;
}

export function AddModels({
  providers,
  models,
  initialProviderId,
  busy,
  error,
  c,
  onConnect,
  onAdd,
  onCustom,
  onAddProvider,
  onCancel,
  onClearError,
}: AddModelsProps) {
  const baseId = useId();
  const [tab, setTab] = useState<"catalog" | "custom">("catalog");
  const [filter, setFilter] = useState("");
  const [showAllProviders, setShowAllProviders] = useState(false);
  const [selected, setSelected] = useState<string[]>([]);
  const [aliases, setAliases] = useState<Record<string, string>>({});
  const [types, setTypes] = useState<Record<string, ModelWorkload>>({});
  const [openAliases, setOpenAliases] = useState<Record<string, boolean>>({});
  const existing = new Set(models.map(row => row.id));
  const existingPublic = new Set(models.map(row => publicModelName(row)));
  const pending = selected.filter(id => !existing.has(id));
  const [selectedProvider, setProviderId] = useState(initialProviderId ?? providers[0]?.id);
  const provider = providers.find(p => p.id === selectedProvider) ?? providers[0];
  const term = filter.trim().toLowerCase();
  const visible = providers.filter(p => !term || p.name.toLowerCase().includes(term) || p.id.includes(term));
  const configuredVisible = visible.filter(p => p.credential);
  const allUnconfiguredVisible = visible.filter(p => !p.credential);
  const unconfiguredVisible =
    term || showAllProviders
      ? allUnconfiguredVisible
      : allUnconfiguredVisible.filter(p => Boolean(p.catalog?.featured) || p.id === provider?.id);
  const hiddenUnconfiguredCount = allUnconfiguredVisible.length - unconfiguredVisible.length;
  const groups = [
    { label: c.configured, items: configuredVisible, isUnconfigured: false },
    { label: c.availableProviders, items: unconfiguredVisible, isUnconfigured: true },
  ];

  const publicCounts = new Map<string, number>();
  for (const id of pending) {
    const pub = (aliases[id] ?? modelName(id).name).trim();
    if (pub) publicCounts.set(pub, (publicCounts.get(pub) ?? 0) + 1);
  }
  function hasConflict(id: string) {
    const pub = (aliases[id] ?? modelName(id).name).trim();
    if (!pub) return true;
    return existingPublic.has(pub) || (publicCounts.get(pub) ?? 0) > 1;
  }
  const anyConflict = pending.some(hasConflict);

  function switchProvider(id: string) {
    setProviderId(id);
    onClearError();
  }

  function updateSelection(ids: string[], add: boolean) {
    const changes = new Set(ids);
    setSelected(previous => add ? [...new Set([...previous, ...ids])] : previous.filter(id => !changes.has(id)));
  }

  function setAlias(id: string, value: string) {
    setAliases(prev => ({ ...prev, [id]: value }));
  }

  function setModelType(id: string, value: ModelWorkload) {
    setTypes(prev => ({ ...prev, [id]: value }));
  }

  function submitPending() {
    if (busy || !pending.length || anyConflict) return;
    onAdd(pending.map(id => {
      const upstream = modelName(id).name;
      const customAlias = aliases[id]?.trim();
      const item: SelectedModelItem = { id };
      if (customAlias && customAlias !== upstream) item.alias = customAlias;
      if (types[id] === "embedding" || types[id] === "decision") item.type = types[id];
      return item;
    }));
  }

  return (
    <>
      <div className="model-tabs" role="tablist" aria-label={c.addModels} onKeyDown={event => {
        if (busy || !["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
        event.preventDefault();
        const next = event.key === "Home" ? "catalog" : event.key === "End" ? "custom" : tab === "catalog" ? "custom" : "catalog";
        setTab(next);
        onClearError();
        document.getElementById(baseId + next)?.focus();
      }}>
        {(["catalog", "custom"] as const).map(key => (
          <button type="button" role="tab" id={baseId + key} key={key} aria-controls={baseId + key + "-panel"}
            data-initial-focus={key === "catalog" ? "" : undefined}
            aria-selected={tab === key} tabIndex={tab === key ? 0 : -1} disabled={busy}
            onClick={() => { setTab(key); onClearError(); }}>
            {key === "catalog" ? c.fromProvider : c.customEndpointTab}
          </button>
        ))}
      </div>
      <div role="tabpanel" id={baseId + "catalog-panel"} aria-labelledby={baseId + "catalog"} hidden={tab !== "catalog"}>
        <div className="picker-grid">
          <div className="picker-providers">
            <label className="picker-search">
              <Search aria-hidden="true" />
              <input type="search" aria-label={c.filterProviders} placeholder={c.filterProviders} value={filter}
                onChange={event => setFilter(event.target.value)} />
            </label>
            {groups.map(({ label, items, isUnconfigured }) => items.length > 0 && (
              <div className="provider-options" key={label} role="group" aria-label={label}>
                <p>{label}</p>
                {items.map(p => {
                  const count = pending.filter(id => id.startsWith(p.id + "/")).length;
                  const text = providerLabel(p);
                  const custom = isCustomProvider(p);
                  return (
                    <button type="button" key={p.id} className="p-opt" aria-label={text} title={text} aria-pressed={p.id === provider?.id} disabled={busy}
                      onClick={() => switchProvider(p.id)}>
                      <ProviderTile provider={custom ? p.name : p.id} kind={custom ? "custom" : "model"} size="sm" /><span>{text}</span>
                      {count > 0
                        ? <small aria-label={c.selectedModels.replace("{n}", String(count))}>{count}</small>
                        : p.credential && <i aria-hidden="true" />}
                    </button>
                  );
                })}
                {isUnconfigured && hiddenUnconfiguredCount > 0 && (
                  <button
                    type="button"
                    className="p-opt more-providers-opt"
                    disabled={busy}
                    onClick={() => setShowAllProviders(true)}
                  >
                    <span>{c.moreProvidersShort.replace("{n}", String(hiddenUnconfiguredCount))}</span>
                  </button>
                )}
              </div>
            ))}
            {!visible.length && <p className="picker-empty">{c.noResults}</p>}
          </div>
          <div className="mobile-provider resource-fields">
            <Select
              label={c.provider}
              value={provider?.id ?? ""}
              disabled={busy}
              searchable
              searchPlaceholder={c.filterProviders}
              emptyText={c.noResults}
              onChange={switchProvider}
              options={providers.map(p => {
                const custom = isCustomProvider(p);
                return {
                  value: p.id,
                  label: providerLabel(p),
                  keywords: p.id,
                  icon: (
                    <ProviderTile
                      provider={custom ? p.name : p.id}
                      kind={custom ? "custom" : "model"}
                      size="sm"
                    />
                  ),
                };
              })}
            />
          </div>
          {provider ? (
            <ProviderModels
              key={provider.id}
              provider={provider}
              existing={existing}
              selected={pending}
              aliases={aliases}
              types={types}
              openAliases={openAliases}
              hasConflict={hasConflict}
              busy={busy}
              c={c}
              onSelect={updateSelection}
              onAliasChange={setAlias}
              onTypeChange={setModelType}
              onToggleAlias={id => setOpenAliases(prev => ({ ...prev, [id]: !prev[id] }))}
              onConnect={input => onConnect(provider.id, input)}
            />
          ) : <p className="picker-empty">{c.noResources}</p>}
        </div>
        {error && <p role="alert" className="form-error modal-form-error">{error}</p>}
        <footer className="modal-footer">
          <div className="selection-summary">
            <span aria-live="polite">{c.selectedModels.replace("{n}", String(pending.length))}</span>
            {pending.slice(0, 2).map(id => {
              const pub = aliases[id]?.trim() || id.slice(id.indexOf("/") + 1);
              return <small key={id} title={id}>{pub}</small>;
            })}
            {pending.length > 2 && <small>+{pending.length - 2}</small>}
          </div>
          <button type="button" className="button" disabled={busy} onClick={onCancel}>{c.cancel}</button>
          <button type="button" className="button primary" disabled={busy || !pending.length || anyConflict} onClick={submitPending}>
            {pending.length ? c.addSelection(pending.length) : c.addModels}
          </button>
        </footer>
      </div>
      <div role="tabpanel" id={baseId + "custom-panel"} aria-labelledby={baseId + "custom"} hidden={tab !== "custom"}>
        <ModelForm
                    providers={providers}
          models={models}
          busy={busy}
          error={error}
          c={c}
          onSave={onCustom}
          onSwitchToProvider={onAddProvider}
          cancel={onCancel}
        />
      </div>
    </>
  );
}

function ProviderModels({
  provider,
  existing,
  selected,
  aliases,
  types,
  openAliases,
  hasConflict,
  busy,
  c,
  onSelect,
  onAliasChange,
  onTypeChange,
  onToggleAlias,
  onConnect,
}: {
  provider: ProviderOption;
  existing: Set<string>;
  selected: string[];
  aliases: Record<string, string>;
  types: Record<string, ModelWorkload>;
  openAliases: Record<string, boolean>;
  hasConflict: (id: string) => boolean;
  busy: boolean;
  c: Copy;
  onSelect: (ids: string[], add: boolean) => void;
  onAliasChange: (id: string, alias: string) => void;
  onTypeChange: (id: string, type: ModelWorkload) => void;
  onToggleAlias: (id: string) => void;
  onConnect: (input: { api_key: string; api_base?: string }) => void;
}) {
  const [search, setSearch] = useState("");
  const optionBaseId = useId();
  const configured = Boolean(provider.credential);
  const input = search.trim();
  const term = input.toLowerCase();
  const prefix = provider.id + "/";
  const picked = new Set(selected);

  const catalogMap = new Map<string, CatalogModel>();
  for (const m of provider.catalog?.models ?? []) catalogMap.set(m.id, m);
  const names = new Set(provider.catalog ? provider.catalog.models.map(m => m.id) : provider.addedModels);
  const manuallySelected = selected.filter(id => id.startsWith(prefix)).map(id => id.slice(prefix.length)).filter(name => !names.has(name));
  const matches = [...names, ...manuallySelected].filter(name => name.toLowerCase().includes(term));
  const unlisted = input && !names.has(input) && !manuallySelected.includes(input);
  const selectableIds = matches.map(name => prefix + name).filter(id => !existing.has(id));
  const allSelected = selectableIds.length > 0 && selectableIds.every(id => picked.has(id));
  const showCustomIdSubtitle = Boolean(isCustomProvider(provider) && provider.credential?.api_base && !isGeneratedCustomId(provider.id) && provider.name !== provider.id);
  const availableWorkloads = providerWorkloads(provider);
  const defaultWorkload = availableWorkloads[0] ?? "chat";
  const canChooseType = availableWorkloads.length > 1;

  function option(name: string, manual = false, index = 0) {
    const id = prefix + name;
    const added = existing.has(id);
    const checked = added || picked.has(id);
    const isSelected = !added && picked.has(id);
    const conflict = isSelected && hasConflict(id);
    const showAliasRow = isSelected && (conflict || Boolean(openAliases[id]) || Boolean(aliases[id] && aliases[id] !== name));
    const caps = manual ? [] : modelCapabilitiesList(catalogMap.get(name), c);
    const labelId = `${optionBaseId}-${manual ? "m" : "c"}-${index}`;

    return (
      <div className="model-option-wrap" key={id}>
        <label className="model-option">
          <input
            type="checkbox"
            checked={checked}
            disabled={!configured || busy || added}
            aria-labelledby={labelId}
            onChange={event => onSelect([id], event.target.checked)}
          />
          <span id={labelId} className="model-option-name">{manual ? c.useModelId(name) : name}</span>
          {caps.length > 0 && (
            <span className="cap-tags">
              {caps.map(tag => <span key={tag} className="cap-tag">{tag}</span>)}
            </span>
          )}
          {added ? (
            <small>{c.alreadyAdded}</small>
          ) : isSelected ? (
            <span className="model-option-actions">
              {manual && canChooseType && (
                <span className="type-toggle" role="group" aria-label={c.modelType}>
                  {availableWorkloads.map(kind => (
                    <button
                      key={kind}
                      type="button"
                      className="type-pill"
                      aria-pressed={(types[id] ?? defaultWorkload) === kind}
                      onClick={event => {
                        event.preventDefault();
                        event.stopPropagation();
                        onTypeChange(id, kind);
                      }}
                    >
                      {kind === "chat" ? c.typeChat : kind === "embedding" ? c.typeEmbedding : c.typeDecision}
                    </button>
                  ))}
                </span>
              )}
              <button
                type="button"
                className="alias-trigger"
                onClick={event => {
                  event.preventDefault();
                  event.stopPropagation();
                  onToggleAlias(id);
                }}
              >
                {c.setAlias}
              </button>
            </span>
          ) : null}
        </label>
        {showAliasRow && (
          <div className="model-alias-row">
            <label>
              <span>{c.alias}</span>
              <input
                type="text"
                value={aliases[id] ?? name}
                spellCheck={false}
                aria-invalid={conflict || undefined}
                onChange={event => onAliasChange(id, event.target.value)}
              />
            </label>
            {conflict && <small className="field-error">{c.aliasConflict}</small>}
          </div>
        )}
      </div>
    );
  }

  return (
    <section className="picker-models">
      <div className="picker-provider-head">
        <ProviderTile provider={isCustomProvider(provider) ? provider.name : provider.id} kind={isCustomProvider(provider) ? "custom" : "model"} size="lg" />
        <div><h3>{provider.name}</h3><small>
          {provider.catalog ? c.modelsInCatalog(provider.catalog.models.length) : c.modelsAdded(provider.addedModels.length)}
          {showCustomIdSubtitle && ` · ${provider.id}`}
        </small></div>
        <span className={"chip " + (configured ? "ok" : "warn")}><i />{configured ? c.configured : c.needsKeyBadge}</span>
      </div>
      {!configured && <div className="picker-connect">
        <div className="picker-connect-head">
          <p>{c.connectProviderInline.replace("{name}", provider.name)}</p>
          {provider.catalog?.doc && (
            <a className="doc-link" href={provider.catalog.doc} target="_blank" rel="noreferrer">
              {c.documentation}<ExternalLink size={12} aria-hidden="true" />
            </a>
          )}
        </div>
        <ProviderKeyForm
          c={c}
          busy={busy}
          endpointMode={provider.catalog?.endpoint_mode}
          endpointPlaceholder={provider.catalog?.base_url_placeholder}
          onSave={onConnect}
        />
      </div>}
      <div className="model-search-row">
        <label className="picker-search">
          {provider.catalog ? <Search aria-hidden="true" /> : <Plus aria-hidden="true" />}
          <input
            type="search"
            aria-label={provider.catalog ? c.filterModelId : c.upstreamModelId}
            placeholder={provider.catalog ? c.filterModelId : c.upstreamModelId}
            value={search}
            onChange={event => setSearch(event.target.value)}
            onKeyDown={event => {
              if (!provider.catalog && event.key === "Enter" && input && configured && !busy) {
                event.preventDefault();
                const fullId = prefix + input;
                if (!existing.has(fullId)) {
                  onSelect([fullId], true);
                  setSearch("");
                }
              }
            }}
            spellCheck={false}
          />
        </label>
        {provider.catalog && (
          <button type="button" className="button sm" disabled={busy || !configured || !selectableIds.length}
            onClick={() => onSelect(selectableIds, !allSelected)}>{allSelected ? c.deselectAll : c.selectAll}</button>
        )}
      </div>
      <div className="picker-list">
        {matches.map((name, i) => option(name, !names.has(name), i))}
        {unlisted ? option(input, true, matches.length) : !matches.length && <p className="picker-empty">{provider.catalog ? c.noResources : c.modelIdHint}</p>}
      </div>
    </section>
  );
}
