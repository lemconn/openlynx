import { useId, useState, type FormEvent } from "react";
import { Eye, EyeOff } from "lucide-react";
import type { ApiId, ModelWorkload, Resource } from "@/shared/api";
import {
  apiWorkload,
  modelName,
  providerWorkloads,
  publicModelName,
  resolveModelWorkload,
  sameOrigin,
  type ProviderOption,
} from "@/shared/catalog";
import { detectProtocol, protocolById, resolveEndpointUrl, splitSavedEndpoint } from "@/shared/endpoints";
import type { Copy } from "@/shared/i18n";
import { EndpointField } from "@/ui/endpoint-field";
import { Select } from "@/ui/select";

export function ModelForm({
  row,
  providers,
  models = [],
  busy,
  error,
  c,
  onSave,
  onSwitchToProvider,
  cancel,
}: {
  row?: Resource;
  providers: ProviderOption[];
  models?: Resource[];
  busy: boolean;
  error?: string;
  c: Copy;
  onSave: (body: object) => void;
  onSwitchToProvider?: () => void;
  cancel: () => void;
}) {
  const initialEndpoint = row?.api_base ? splitSavedEndpoint(row.api_base) : { baseUrl: "", api: "chat-completions" as ApiId };
  const initialNamespace = row ? modelName(row.id).provider : "openlynx";
  const customEndpointModel = !row || initialNamespace === "openlynx";
  const createModel = !row;
  const providerBoundModelEdit = Boolean(row) && !customEndpointModel;

  const [upstreamModel, setUpstreamModel] = useState(() => (row ? modelName(row.id).name : ""));
  const [alias, setAlias] = useState(() => (
    !row ? "" : customEndpointModel ? (row.alias ?? "") : (row.alias ?? modelName(row.id).name)
  ));
  const [modelType, setModelType] = useState<ModelWorkload>(() => (
    row ? resolveModelWorkload(row, providers) : "chat"
  ));
  const [base, setBase] = useState(initialEndpoint.baseUrl);
  const [api, setApi] = useState<ApiId>(initialEndpoint.api);
  const [secret, setSecret] = useState("");
  const [secretVisible, setSecretVisible] = useState(false);
  const [keepQuery, setKeepQuery] = useState(true);

  const keyInputId = useId();
  const effectiveUpstreamName = upstreamModel.trim();
  const resolvedEndpoint = customEndpointModel
    ? resolveEndpointUrl(base, api, effectiveUpstreamName)
    : undefined;
  const savedQuery = Boolean(row?.has_url_query && resolvedEndpoint && row.api_base === resolvedEndpoint);
  const providerOption = !customEndpointModel ? providers.find(p => p.id === initialNamespace) : undefined;
  const provider = providerOption?.catalog;
  const lookupModelName = initialNamespace === "google" || initialNamespace === "google-vertex"
    ? effectiveUpstreamName.replace(/^models\//, "")
    : effectiveUpstreamName;
  const catalogEntry = provider?.models.find(m => m.id === lookupModelName);
  const isCatalogModel = Boolean(catalogEntry);
  const catalogMultiWorkload = catalogEntry?.apis
    ? new Set(catalogEntry.apis.map(apiWorkload)).size > 1
    : false;
  const availableWorkloads = providerOption ? providerWorkloads(providerOption) : ["chat" as const];
  const showModelTypeEdit = Boolean(
    providerBoundModelEdit && providerOption && (!isCatalogModel || catalogMultiWorkload) && availableWorkloads.length > 1,
  );
  const keepCredential = Boolean(row?.has_api_key && sameOrigin(row.api_base, resolvedEndpoint));
  const headerPreview = customEndpointModel && resolvedEndpoint ? protocolById(api).header : undefined;

  const effectivePublicName = customEndpointModel ? (alias.trim() || effectiveUpstreamName) : alias.trim();
  const candidateModelId = effectiveUpstreamName ? `${initialNamespace}/${effectiveUpstreamName}` : "";
  const nameConflict = Boolean(effectivePublicName) && models.some(other => (
    other.id !== row?.id && (publicModelName(other) === effectivePublicName || other.id === candidateModelId)
  ));

  function handleBaseChange(next: string) {
    const pasted = detectProtocol(next);
    if (pasted) setApi(pasted.id);
    setBase(next);
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    const trimmedKey = secret.trim();
    const upstream = upstreamModel.trim();
    const trimmedAlias = alias.trim();
    const body: Record<string, unknown> = { id: `${initialNamespace}/${upstream}` };
    if (trimmedAlias && trimmedAlias !== upstream) {
      body.alias = trimmedAlias;
    }
    if (customEndpointModel && resolvedEndpoint) {
      body.api_base = resolvedEndpoint;
      if (savedQuery && keepQuery) body.has_url_query = true;
    } else if (row?.has_api_key) {
      body.api_key = null;
    }
    if (providerBoundModelEdit) {
      if (showModelTypeEdit) {
        if (modelType === "embedding" || modelType === "decision") body.type = modelType;
      } else if (row?.type && (!providerOption || isCatalogModel)) {
        body.type = row.type;
      }
    }
    if (customEndpointModel && trimmedKey) body.api_key = trimmedKey;
    onSave(body);
  }

  const submitDisabled = busy
    || !effectiveUpstreamName
    || (providerBoundModelEdit && !alias.trim())
    || nameConflict
    || (customEndpointModel && (!resolvedEndpoint || (!keepCredential && !secret.trim())));

  return (
    <form
      onSubmit={submit}
      autoComplete="off"
      className={"resource-form" + (createModel ? " custom-model-form" : "")}
    >
      <fieldset className="resource-fields" disabled={busy}>
        {createModel && customEndpointModel && onSwitchToProvider && (
          <p className="form-note">
            {c.preferProviderHint}{" "}
            <button type="button" className="inline-link" onClick={onSwitchToProvider}>
              {c.addProvider}
            </button>
          </p>
        )}

        {customEndpointModel ? (
          <div className="model-id-row">
            <div>
              <label>
                {c.customModelId}
                <input
                  value={upstreamModel}
                  onChange={e => setUpstreamModel(e.target.value)}
                  required
                  placeholder="deepseek/deepseek-flash"
                  spellCheck={false}
                  aria-invalid={(!alias.trim() && nameConflict) || undefined}
                  aria-describedby={!alias.trim() && nameConflict ? "custom-model-hint" : undefined}
                />
              </label>
              {!alias.trim() && nameConflict && (
                <small id="custom-model-hint" className="field-error">{c.aliasConflict}</small>
              )}
            </div>
            <div>
              <label>
                {c.alias}
                <input
                  value={alias}
                  onChange={e => setAlias(e.target.value)}
                  placeholder={effectiveUpstreamName || c.optional}
                  spellCheck={false}
                  aria-invalid={(Boolean(alias.trim()) && nameConflict) || undefined}
                  aria-describedby={Boolean(alias.trim()) && nameConflict ? "custom-alias-hint" : undefined}
                />
              </label>
              {Boolean(alias.trim()) && nameConflict && (
                <small id="custom-alias-hint" className="field-error">{c.aliasConflict}</small>
              )}
            </div>
          </div>
        ) : (
          <>
            <div>
              <label>
                {c.publicName}
                <input
                  value={alias}
                  onChange={e => setAlias(e.target.value)}
                  required
                  spellCheck={false}
                  aria-invalid={nameConflict || undefined}
                />
              </label>
              {nameConflict && <small className="field-error">{c.aliasConflict}</small>}
            </div>
            <div>
              <label>
                {c.upstreamModel}
                <input
                  value={upstreamModel}
                  onChange={e => setUpstreamModel(e.target.value)}
                  required
                  list={provider ? "model-suggestions" : undefined}
                  spellCheck={false}
                />
              </label>
              {provider && (
                <datalist id="model-suggestions">
                  {provider.models.map(model => (
                    <option key={model.id} value={model.id} />
                  ))}
                </datalist>
              )}
            </div>
            {showModelTypeEdit && (
              <Select
                label={c.modelType}
                value={modelType}
                onChange={value => setModelType(value as ModelWorkload)}
                options={availableWorkloads.map(kind => ({
                  value: kind,
                  label: kind === "chat" ? c.typeChat : kind === "embedding" ? c.typeEmbedding : c.typeDecision,
                }))}
              />
            )}
          </>
        )}

        {customEndpointModel && (
          <EndpointField
            c={c}
            value={base}
            api={api}
            onApiChange={setApi}
            apis={[api]}
            onApisChange={() => {}}
            multiApi={false}
            resolvedEndpoint={resolvedEndpoint}
            resolvedEndpoints={[]}
            keptQuery={savedQuery && keepQuery}
            onChange={handleBaseChange}
          />
        )}

        {customEndpointModel && savedQuery && (
          <div>
            <label className="checkbox">
              <input type="checkbox" checked={keepQuery} onChange={e => setKeepQuery(e.target.checked)} />
              {c.querySaved}
            </label>
            <small>{c.queryHint}</small>
          </div>
        )}

        {customEndpointModel && (
          <div className="field-group">
            <label htmlFor={keyInputId}>{c.upstreamKey}</label>
            <div className="secret-control">
              <input
                id={keyInputId}
                type={secretVisible ? "text" : "password"}
                autoComplete="new-password"
                required={!keepCredential}
                aria-describedby={row?.has_api_key ? "key-hint" : undefined}
                value={secret}
                onChange={e => setSecret(e.target.value)}
              />
              <button
                type="button"
                className="secret-toggle"
                aria-label={secretVisible ? c.hideKey : c.showKey}
                title={secretVisible ? c.hideKey : c.showKey}
                onClick={() => setSecretVisible(v => !v)}
              >
                {secretVisible ? <EyeOff size={15} aria-hidden="true" /> : <Eye size={15} aria-hidden="true" />}
              </button>
            </div>
            {keepCredential ? (
              <small id="key-hint">{c.keepKey}</small>
            ) : row?.has_api_key ? (
              <small id="key-hint">{c.newDestinationKey}</small>
            ) : null}
            {headerPreview && <output aria-label={c.authHeader} className="endpoint-preview">{headerPreview}</output>}
          </div>
        )}
      </fieldset>
      {error && <p role="alert" className="form-error modal-form-error">{error}</p>}
      <footer className="modal-footer">
        <button type="button" className="button" disabled={busy} onClick={cancel}>{c.cancel}</button>
        <button type="submit" className="button primary" disabled={submitDisabled}>
          {createModel ? c.addEndpoint : c.save}
        </button>
      </footer>
    </form>
  );
}
