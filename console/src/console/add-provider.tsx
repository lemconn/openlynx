import { useId, useState } from "react";
import { Building2, ChevronRight, Plus, Search } from "lucide-react";
import type { Resource } from "./api";
import type { Copy } from "./copy";
import { ProviderTile } from "./provider-logo";
import type { ProviderOption } from "./resource-fields";
import { ResourceForm } from "./resource-form";

interface AddProviderProps {
  providers: ProviderOption[];
  models: Resource[];
  initialTab?: "catalog" | "custom";
  busy: boolean;
  error?: string;
  c: Copy;
  onSelectBuiltin: (provider: ProviderOption) => void;
  onSaveCustom: (body: object) => void;
  onNamePreview: (name: string) => void;
  onCancel: () => void;
  onClearError: () => void;
}

export function AddProvider({
  providers,
  models,
  initialTab = "catalog",
  busy,
  error,
  c,
  onSelectBuiltin,
  onSaveCustom,
  onNamePreview,
  onCancel,
  onClearError,
}: AddProviderProps) {
  const baseId = useId();
  const [tab, setTab] = useState<"catalog" | "custom">(initialTab);
  const [filter, setFilter] = useState("");
  const [customDraftName, setCustomDraftName] = useState("");

  const term = filter.trim().toLowerCase();
  const matchesTerm = (p: ProviderOption) =>
    !term
    || p.name.toLowerCase().includes(term)
    || p.id.toLowerCase().includes(term)
    || Boolean(p.catalog?.key_env?.toLowerCase().includes(term));

  const unconfiguredBuiltins = providers.filter(p => Boolean(p.catalog) && !p.credential);
  const filtered = unconfiguredBuiltins.filter(matchesTerm);
  const configuredMatches = term
    ? providers.filter(p => Boolean(p.catalog) && Boolean(p.credential) && matchesTerm(p))
    : [];

  function switchTab(next: "catalog" | "custom") {
    setTab(next);
    onClearError();
  }

  function switchToCustomWithQuery() {
    const query = filter.trim();
    setCustomDraftName(query);
    onNamePreview(query);
    switchTab("custom");
  }

  return (
    <div className="add-provider">
      <div
        className="model-tabs"
        role="tablist"
        aria-label={c.addProvider}
        onKeyDown={event => {
          if (busy || !["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
          event.preventDefault();
          const next =
            event.key === "Home"
              ? "catalog"
              : event.key === "End"
                ? "custom"
                : tab === "catalog"
                  ? "custom"
                  : "catalog";
          switchTab(next);
          document.getElementById(baseId + next)?.focus();
        }}
      >
        {(["catalog", "custom"] as const).map(key => (
          <button
            type="button"
            role="tab"
            id={baseId + key}
            key={key}
            aria-controls={baseId + key + "-panel"}
            aria-selected={tab === key}
            tabIndex={tab === key ? 0 : -1}
            disabled={busy}
            onClick={() => switchTab(key)}
          >
            {key === "catalog" ? c.builtinCatalogTab : c.customEndpointTab}
          </button>
        ))}
      </div>

      <div
        role="tabpanel"
        id={baseId + "catalog-panel"}
        aria-labelledby={baseId + "catalog"}
        hidden={tab !== "catalog"}
        className="add-provider-panel"
      >
        <div className="catalog-search-wrap">
          <label className="picker-search">
            <Search aria-hidden="true" />
            <input
              type="search"
              aria-label={c.filterProviders}
              placeholder={c.filterProviders}
              data-initial-focus={tab === "catalog" ? "" : undefined}
              value={filter}
              onChange={event => setFilter(event.target.value)}
            />
          </label>
        </div>

        {filtered.length > 0 ? (
          <div className="catalog-provider-list" role="list" aria-label={c.builtinCatalogTab}>
            {filtered.map(p => (
              <button
                type="button"
                key={p.id}
                role="listitem"
                className="catalog-provider-item"
                disabled={busy}
                onClick={() => onSelectBuiltin(p)}
              >
                <ProviderTile provider={p.id} size="md" />
                <span className="catalog-provider-meta">
                  <strong>{p.name}</strong>
                  <small>{c.modelsInCatalog(p.catalog!.models.length)}</small>
                </span>
                <span className="catalog-connect-action">
                  {c.connectNow}
                  <ChevronRight aria-hidden="true" />
                </span>
              </button>
            ))}
          </div>
        ) : (
          <div className="catalog-empty">
            <Building2 aria-hidden="true" />
            <strong>
              {unconfiguredBuiltins.length === 0 && !term
                ? c.allBuiltinsConfigured
                : configuredMatches.length > 0
                  ? c.providerAlreadyConfigured.replace("{name}", configuredMatches[0].name)
                  : c.noResults}
            </strong>
            {unconfiguredBuiltins.length === 0 && !term ? (
              <button type="button" className="button primary sm" onClick={() => switchTab("custom")}>
                <Plus aria-hidden="true" />
                {c.customEndpointTab}
              </button>
            ) : (
              filter.trim() && (
                <button
                  type="button"
                  className={configuredMatches.length > 0 ? "button sm" : "button primary sm"}
                  onClick={switchToCustomWithQuery}
                >
                  <Plus aria-hidden="true" />
                  {c.useCustomProvider.replace("{name}", filter.trim())}
                </button>
              )
            )}
          </div>
        )}

        <footer className="modal-footer">
          <button type="button" className="button" disabled={busy} onClick={onCancel}>
            {c.cancel}
          </button>
        </footer>
      </div>

      <div
        role="tabpanel"
        id={baseId + "custom-panel"}
        aria-labelledby={baseId + "custom"}
        hidden={tab !== "custom"}
      >
        <ResourceForm
          key={customDraftName}
          kind="providers"
          initialName={customDraftName}
          providers={providers}
          models={models}
          busy={busy}
          error={error}
          c={c}
          cancel={onCancel}
          onNamePreview={onNamePreview}
          onSave={onSaveCustom}
        />
      </div>
    </div>
  );
}
