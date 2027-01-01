import { useState } from "react";
import { Building2, ChevronDown, ChevronRight, ChevronUp } from "lucide-react";
import type { Resource } from "@/shared/api";
import type { Copy } from "@/shared/i18n";
import { ProviderTile } from "@/ui/provider-logo";
import { isCustomProvider, isGeneratedCustomId, providerLabel, type ProviderOption } from "@/shared/catalog";

export function ProviderCards({ providers, term, c, onConnect, onBrowse, onManage }: {
  providers: ProviderOption[];
  term: string;
  c: Copy;
  onConnect: (provider: ProviderOption) => void;
  onBrowse: (id: string) => void;
  onManage: (credential: Resource) => void;
}) {
  const [showAll, setShowAll] = useState(false);

  const visible = term
    ? providers.filter(p => p.id.includes(term) || p.name.toLowerCase().includes(term)
      || p.addedModels.some(model => model.toLowerCase().includes(term))
      || p.catalog?.models.some(model => model.id.toLowerCase().includes(term)))
    : showAll
      ? providers
      : providers.filter(p => Boolean(p.credential) || Boolean(p.catalog?.featured));

  const primaryCount = term
    ? visible.length
    : providers.filter(p => Boolean(p.credential) || Boolean(p.catalog?.featured)).length;
  const extraCount = term ? 0 : Math.max(0, providers.length - primaryCount);

  if (!visible.length) {
    return <div className="panel feedback"><Building2 /><strong>{term ? c.noResults : c.noResources}</strong></div>;
  }
  return (
    <>
      <div className="provider-grid">
        {visible.map(provider => {
          const { credential, catalog } = provider;
          const custom = isCustomProvider(provider);
          const titleId = `provider-name-${provider.id}`;
          const showIdSubtitle = Boolean(custom && credential?.api_base && !isGeneratedCustomId(provider.id) && provider.name !== provider.id);
          const idLabel = showIdSubtitle ? `provider-id-${provider.id}` : undefined;
          const description = idLabel ? titleId + " " + idLabel : titleId;
          return (
            <article key={provider.id} className={`card provider-card${credential ? "" : " unconfigured"}`} aria-labelledby={titleId} aria-describedby={idLabel}>
              <header>
                <ProviderTile provider={custom ? provider.name : provider.id} kind={custom ? "custom" : "model"} size="lg" />
                <div>
                  <h2 id={titleId}>{provider.name}</h2>
                  {idLabel && <small className="provider-id" id={idLabel}>{provider.id}</small>}
                  <button type="button" className="catalog-link" aria-describedby={description}
                    aria-label={catalog ? undefined : c.addModelsFor(providerLabel(provider))} onClick={() => onBrowse(provider.id)}>
                    {catalog ? c.modelsInCatalog(catalog.models.length) : c.addModels}<ChevronRight aria-hidden="true" />
                  </button>
                </div>
                {credential && <span className="chip ok"><i />{c.configured}</span>}
              </header>
              <footer>
                <span>{credential ? c.modelsAdded(provider.addedModels.length) : c.notConfigured}</span>
                <button
                  type="button" className="button sm" aria-describedby={description}
                  onClick={() => credential ? onManage(credential) : onConnect(provider)}
                >
                  {credential ? c.manageProvider : c.connectNow}
                </button>
              </footer>
            </article>
          );
        })}
      </div>
      {extraCount > 0 && (
        <div className="more-providers-row">
          <button
            type="button"
            className="more-providers-btn"
            aria-expanded={showAll}
            onClick={() => setShowAll(prev => !prev)}
          >
            <span>{showAll ? c.fewerProviders : c.moreProviders.replace("{n}", String(extraCount))}</span>
            {showAll ? <ChevronUp aria-hidden="true" /> : <ChevronDown aria-hidden="true" />}
          </button>
        </div>
      )}
    </>
  );
}
