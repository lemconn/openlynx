import { useId, useState, type FormEvent } from "react";
import { Eye, EyeOff } from "lucide-react";
import type { ApiId, Resource } from "@/shared/api";
import { generateCustomProviderId, sameOrigin, type ProviderOption } from "@/shared/catalog";
import { detectProtocol, protocolById, resolveProviderEndpoints, splitSavedEndpoint } from "@/shared/endpoints";
import type { Copy } from "@/shared/i18n";
import { EndpointField } from "@/ui/endpoint-field";
import { ProviderTile } from "@/ui/provider-logo";
import { Select } from "@/ui/select";

export function ProviderForm({
  row,
  initialName,
  providers,
  busy,
  error,
  c,
  onSave,
  onNamePreview,
  cancel,
}: {
  row?: Resource;
  initialName?: string;
  providers: ProviderOption[];
  busy: boolean;
  error?: string;
  c: Copy;
  onSave: (body: object) => void;
  onNamePreview?: (name: string) => void;
  cancel: () => void;
}) {
  const initialEndpoint = row?.api_base ? splitSavedEndpoint(row.api_base) : { baseUrl: "", api: "chat-completions" as ApiId };
  const customProvider = !row || Boolean(row.api_base);

  const [generatedId] = useState(() => row?.id ?? generateCustomProviderId(providers));
  const [id, setId] = useState(row?.id ?? "");
  const [name, setName] = useState(row?.name?.trim() ?? initialName ?? "");
  const [base, setBase] = useState(initialEndpoint.baseUrl);
  const [api, setApi] = useState<ApiId>(initialEndpoint.api);
  const [apis, setApis] = useState<ApiId[]>(() => row?.apis?.length ? row.apis : [initialEndpoint.api]);
  const [secret, setSecret] = useState("");
  const [secretVisible, setSecretVisible] = useState(false);
  const [keepQuery, setKeepQuery] = useState(true);

  const keyInputId = useId();
  const effectiveId = customProvider ? (row?.id ?? generatedId) : id;
  const resolvedEndpoints = customProvider ? resolveProviderEndpoints(base, apis) : [];
  const resolvedEndpoint = customProvider ? resolvedEndpoints[0] : undefined;
  const savedQuery = Boolean(row?.has_api_key && row?.has_url_query && resolvedEndpoint && row.api_base === resolvedEndpoint);
  const keepCredential = Boolean(
    row?.has_api_key && row.id === effectiveId && (!customProvider || sameOrigin(row.api_base, resolvedEndpoint)),
  );
  const headerPreview = customProvider && resolvedEndpoint
    ? Array.from(new Set(apis.map(item => protocolById(item).header))).join(" · ")
    : undefined;

  function handleBaseChange(next: string) {
    const pasted = detectProtocol(next);
    if (pasted) {
      setApi(pasted.id);
      if (customProvider) {
        setApis(prev => prev.includes(pasted.id) ? prev : prev.length === 1 && !row ? [pasted.id] : [pasted.id, ...prev]);
      }
    }
    if (customProvider && row && !sameOrigin(row.api_base, resolveProviderEndpoints(next, pasted?.id ? [pasted.id] : apis)[0])) {
      setSecret("");
    }
    setBase(next);
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    const trimmedKey = secret.trim();
    const body: Record<string, unknown> = { id: effectiveId.trim() };
    if (customProvider && resolvedEndpoint) {
      body.api_base = resolvedEndpoint;
      if (savedQuery && keepQuery) body.has_url_query = true;
      if (name.trim()) body.name = name.trim();
      if (apis.length > 1) body.apis = apis;
      else if (row?.apis?.length) body.apis = [];
    }
    if (trimmedKey) body.api_key = trimmedKey;
    onSave(body);
  }

  const submitDisabled = busy
    || (customProvider ? !name.trim() || !resolvedEndpoint : !id.trim())
    || (!keepCredential && !secret.trim());

  return (
    <form
      onSubmit={submit}
      autoComplete="off"
      className={"resource-form" + (customProvider ? " custom-provider-form" : "")}
    >
      <fieldset className="resource-fields" disabled={busy}>
        {customProvider ? (
          <label>
            {c.providerName}
            <input
              value={name}
              required
              data-initial-focus=""
              placeholder="SiliconFlow"
              onChange={e => {
                setName(e.target.value);
                onNamePreview?.(e.target.value);
              }}
            />
          </label>
        ) : (
          <Select
            label={c.provider}
            value={id}
            searchable
            searchPlaceholder={c.filterProviders}
            emptyText={c.noResults}
            onChange={next => {
              setSecret("");
              setId(next);
            }}
            options={providers
              .filter(p => p.id === row?.id || !p.credential)
              .map(p => ({
                value: p.id,
                label: p.name,
                keywords: p.id,
                icon: <ProviderTile provider={p.id} size="sm" />,
              }))}
          />
        )}

        {customProvider && (
          <EndpointField
            c={c}
            value={base}
            api={api}
            onApiChange={setApi}
            apis={apis}
            onApisChange={setApis}
            multiApi
            resolvedEndpoint={resolvedEndpoint}
            resolvedEndpoints={resolvedEndpoints}
            keptQuery={savedQuery && keepQuery}
            onChange={handleBaseChange}
          />
        )}

        {customProvider && savedQuery && (
          <div>
            <label className="checkbox">
              <input type="checkbox" checked={keepQuery} onChange={e => setKeepQuery(e.target.checked)} />
              {c.querySaved}
            </label>
            <small>{c.queryHint}</small>
          </div>
        )}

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
      </fieldset>
      {error && <p role="alert" className="form-error modal-form-error">{error}</p>}
      <footer className="modal-footer">
        <button type="button" className="button" disabled={busy} onClick={cancel}>{c.cancel}</button>
        <button type="submit" className="button primary" disabled={submitDisabled}>
          {customProvider ? (row ? c.save : c.addProvider) : c.save}
        </button>
      </footer>
    </form>
  );
}
