import { useId, useState, type FormEvent } from "react";
import { Eye, EyeOff, Plus, X } from "lucide-react";
import type { ApiId, McpTransport, ModelWorkload, Resource, ResourceKind } from "./api";
import type { Copy } from "./copy";
import { EndpointField } from "./endpoint-field";
import {
  detectProtocol,
  protocolById,
  resolveEndpointUrl,
  resolveProviderEndpoints,
  splitSavedEndpoint,
} from "./provider-endpoints";
import {
  apiWorkload,
  modelName,
  providerWorkloads,
  publicModelName,
  resolveModelWorkload,
  type ProviderOption,
} from "./resource-fields";
import { ProviderTile } from "./provider-logo";
import { Select } from "./select";

function sameOrigin(saved: string | null | undefined, next: string | undefined) {
  if (!saved || !next) return false;
  try { return new URL(saved).origin === new URL(next).origin; }
  catch { return false; }
}

function generateCustomProviderId(existing: ProviderOption[]) {
  const used = new Set(existing.map(p => p.id));
  for (let attempt = 0; attempt < 16; attempt++) {
    const bytes = new Uint8Array(4);
    if (typeof crypto !== "undefined" && crypto.getRandomValues) {
      crypto.getRandomValues(bytes);
    } else {
      for (let i = 0; i < 4; i++) bytes[i] = Math.floor(Math.random() * 256);
    }
    const hex = Array.from(bytes, b => b.toString(16).padStart(2, "0")).join("");
    const candidate = `openlynx-${hex}`;
    if (!used.has(candidate)) return candidate;
  }
  return `openlynx-${Date.now().toString(16).slice(-8)}`;
}

export function ResourceForm({
  kind,
  row,
  initialName,
  providers,
  models = [],
  busy,
  error,
  c,
  onSave,
  onNamePreview,
  onSwitchToProvider,
  cancel,
}: {
  kind: ResourceKind;
  row?: Resource;
  initialName?: string;
  providers: ProviderOption[];
  models?: Resource[];
  busy: boolean;
  error?: string;
  c: Copy;
  onSave: (body: object) => void;
  onNamePreview?: (name: string) => void;
  onSwitchToProvider?: () => void;
  cancel: () => void;
}) {
  const initialEndpoint = row?.api_base ? splitSavedEndpoint(row.api_base) : { baseUrl: "", api: "chat-completions" as ApiId };
  const initialNamespace = row ? modelName(row.id).provider : "openlynx";
  const initialCustomEndpointModel = kind === "models" && (!row || initialNamespace === "openlynx");

  const [generatedId] = useState(() => row?.id ?? generateCustomProviderId(providers));
  const [id, setId] = useState(row?.id ?? "");
  const [name, setName] = useState(row?.name?.trim() ?? initialName ?? "");
  const [upstreamModel, setUpstreamModel] = useState(() => (row && kind === "models" ? modelName(row.id).name : ""));
  const [alias, setAlias] = useState(() => (
    !row || kind !== "models" ? "" : initialCustomEndpointModel ? (row.alias ?? "") : (row.alias ?? modelName(row.id).name)
  ));
  const [modelType, setModelType] = useState<ModelWorkload>(() => (
    row ? resolveModelWorkload(row, providers) : "chat"
  ));
  const [base, setBase] = useState(initialEndpoint.baseUrl);
  const [api, setApi] = useState<ApiId>(initialEndpoint.api);
  const [apis, setApis] = useState<ApiId[]>(() => row?.apis?.length ? row.apis : [initialEndpoint.api]);
  const [secret, setSecret] = useState("");
  const [secretVisible, setSecretVisible] = useState(false);
  const [mcpTransport, setMcpTransport] = useState<McpTransport>(() => (
    row?.transport === "stdio" || Boolean(row?.command) ? "stdio" : "http"
  ));
  const [url, setUrl] = useState(row?.url ?? "");
  const [command, setCommand] = useState(row?.command ?? "");
  const [mcpArgs, setMcpArgs] = useState<string[]>(row?.args ?? []);
  const [cwd, setCwd] = useState(row?.cwd ?? "");
  const [envEntries, setEnvEntries] = useState<{ key: string; value: string; visible: boolean }[]>(() => (
    row?.env ? Object.entries(row.env).map(([key, value]) => ({ key, value, visible: false })) : []
  ));
  const [tools, setTools] = useState(row?.allowed_tools ?? [""]);
  const [removeToken, setRemoveToken] = useState(false);
  const [keepQuery, setKeepQuery] = useState(true);

  const keyInputId = useId();
  const createModel = kind === "models" && !row;
  const customProvider = kind === "providers" && (!row || Boolean(row.api_base));
  const customEndpointModel = kind === "models" && (!row || initialNamespace === "openlynx");
  const providerBoundModelEdit = kind === "models" && Boolean(row) && !customEndpointModel;
  const effectiveId = customProvider ? (row?.id ?? generatedId) : id;
  const namespace = kind === "models"
    ? (customEndpointModel ? "openlynx" : initialNamespace)
    : modelName(effectiveId.trim()).provider;
  const hasEndpoint = customProvider || customEndpointModel;
  const effectiveUpstreamName = kind === "models" ? upstreamModel.trim() : modelName(id.trim()).name;
  const resolvedEndpoints = customProvider ? resolveProviderEndpoints(base, apis) : [];
  const resolvedEndpoint = hasEndpoint
    ? (customProvider ? resolvedEndpoints[0] : resolveEndpointUrl(base, api, effectiveUpstreamName))
    : undefined;
  const savedQuery = Boolean(row?.has_url_query && resolvedEndpoint && row.api_base === resolvedEndpoint);
  const providerOption = !hasEndpoint ? providers.find(p => p.id === namespace) : undefined;
  const provider = providerOption?.catalog;
  const lookupModelName = namespace === "google" ? effectiveUpstreamName.replace(/^models\//, "") : effectiveUpstreamName;
  const catalogEntry = provider?.models.find(m => m.id === lookupModelName);
  const isCatalogModel = Boolean(catalogEntry);
  const catalogMultiWorkload = catalogEntry?.apis
    ? new Set(catalogEntry.apis.map(apiWorkload)).size > 1
    : false;
  const availableWorkloads = providerOption ? providerWorkloads(providerOption) : ["chat" as const];
  const showModelTypeEdit = Boolean(
    providerBoundModelEdit && providerOption && (!isCatalogModel || catalogMultiWorkload) && availableWorkloads.length > 1,
  );
  const keepCredential = row?.has_api_key && (kind === "providers"
    ? row.id === effectiveId && (!customProvider || sameOrigin(row.api_base, resolvedEndpoint))
    : kind === "mcps" ? sameOrigin(row.url, url) : sameOrigin(row.api_base, resolvedEndpoint));
  const clearToken = Boolean(keepCredential && removeToken);
  const headerPreview = hasEndpoint && resolvedEndpoint
    ? (customProvider
      ? Array.from(new Set(apis.map(item => protocolById(item).header))).join(" · ")
      : protocolById(api).header)
    : undefined;

  const effectivePublicName = kind === "models"
    ? (customEndpointModel ? (alias.trim() || effectiveUpstreamName) : alias.trim())
    : "";
  const candidateModelId = kind === "models" && effectiveUpstreamName ? `${namespace}/${effectiveUpstreamName}` : "";
  const nameConflict = kind === "models" && Boolean(effectivePublicName) && models.some(other => (
    other.id !== row?.id && (publicModelName(other) === effectivePublicName || other.id === candidateModelId)
  ));

  function handleBaseChange(next: string) {
    const pasted = detectProtocol(next);
    if (pasted) {
      setApi(pasted.id);
      if (customProvider) {
        setApis(prev => prev.includes(pasted.id) ? prev : prev.length === 1 && !row ? [pasted.id] : [pasted.id, ...prev]);
      }
    }
    if (customProvider && row && !sameOrigin(row.api_base, resolveEndpointUrl(next, pasted?.id ?? apis[0]))) {
      setSecret("");
    }
    setBase(next);
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    const trimmedKey = secret.trim();
    const body: Record<string, unknown> = { id: kind === "keys" ? effectiveId : effectiveId.trim() };
    if (kind === "models") {
      const upstream = upstreamModel.trim();
      const trimmedAlias = alias.trim();
      body.id = `${namespace}/${upstream}`;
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
    } else if (hasEndpoint && resolvedEndpoint) {
      body.api_base = resolvedEndpoint;
      if (savedQuery && keepQuery) body.has_url_query = true;
    }
    if (customProvider) {
      if (name.trim()) body.name = name.trim();
      if (apis.length > 1) body.apis = apis;
      else if (row?.apis?.length) body.apis = [];
    }
    if (kind === "mcps") {
      body.transport = mcpTransport;
      body.allowed_tools = tools;
      if (mcpTransport === "stdio") {
        body.command = command.trim();
        if (mcpArgs.length) body.args = mcpArgs;
        if (cwd.trim()) body.cwd = cwd.trim();
        const envObj: Record<string, string> = {};
        for (const entry of envEntries) {
          const key = entry.key.trim();
          if (key) envObj[key] = entry.value;
        }
        if (Object.keys(envObj).length) body.env = envObj;
      } else {
        body.url = url.trim();
      }
    }
    if (kind === "mcps" && mcpTransport === "http" && (clearToken || (row?.has_api_key && !keepCredential && !trimmedKey))) body.api_key = null;
    else if ((kind === "providers" || (kind === "mcps" && mcpTransport === "http") || hasEndpoint) && trimmedKey) body.api_key = trimmedKey;
    onSave(body);
  }

  const submitDisabled = busy
    || (customProvider ? !name.trim() : kind === "models" ? !effectiveUpstreamName || (providerBoundModelEdit && !alias.trim()) || nameConflict : !id.trim())
    || (hasEndpoint && !resolvedEndpoint)
    || ((kind === "providers" || hasEndpoint) && !keepCredential && !secret.trim());

  return (
    <form
      onSubmit={submit}
      autoComplete="off"
      className={"resource-form" + (customProvider ? " custom-provider-form" : createModel ? " custom-model-form" : "")}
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
        ) : kind === "providers" ? (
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
        ) : customEndpointModel ? (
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
        ) : providerBoundModelEdit ? (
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
        ) : (
          <label>
            {kind === "mcps" ? c.serverId : c.keyId}
            <input
              value={id}
              onChange={e => setId(e.target.value)}
              required
              spellCheck={false}
            />
          </label>
        )}

        {hasEndpoint && (
          <EndpointField
            c={c}
            value={base}
            api={api}
            onApiChange={setApi}
            apis={apis}
            onApisChange={setApis}
            multiApi={customProvider}
            resolvedEndpoint={resolvedEndpoint}
            resolvedEndpoints={resolvedEndpoints}
            keptQuery={savedQuery && keepQuery}
            onChange={handleBaseChange}
          />
        )}

        {hasEndpoint && savedQuery && (
          <div>
            <label className="checkbox">
              <input type="checkbox" checked={keepQuery} onChange={e => setKeepQuery(e.target.checked)} />
              {c.querySaved}
            </label>
            <small>{c.queryHint}</small>
          </div>
        )}

        {kind === "mcps" && (
          <>
            <Select
              label={c.transport}
              value={mcpTransport}
              onChange={value => setMcpTransport(value as McpTransport)}
              options={[
                { value: "http", label: c.transportHttp },
                { value: "stdio", label: c.transportStdio },
              ]}
            />
            {mcpTransport === "http" ? (
              <label>
                {c.upstreamUrl}
                <input type="url" required value={url} onChange={e => setUrl(e.target.value)} spellCheck={false} />
              </label>
            ) : (
              <>
                <label>
                  {c.command}
                  <input value={command} required placeholder="npx" onChange={e => setCommand(e.target.value)} spellCheck={false} />
                </label>
                <fieldset className="tool-fields">
                  <legend>{c.arguments}</legend>
                  {mcpArgs.map((arg, i) => (
                    <div className="tool-entry" key={i}>
                      <input
                        value={arg}
                        aria-label={c.argumentItem.replace("{n}", String(i + 1))}
                        spellCheck={false}
                        onChange={e => setMcpArgs(mcpArgs.map((old, n) => n === i ? e.target.value : old))}
                      />
                      <button
                        className="icon-button"
                        type="button"
                        aria-label={c.removeArgument.replace("{n}", String(i + 1))}
                        onClick={() => setMcpArgs(mcpArgs.filter((_, n) => n !== i))}
                      >
                        <X />
                      </button>
                    </div>
                  ))}
                  <button className="button sm" type="button" onClick={() => setMcpArgs([...mcpArgs, ""])}>
                    <Plus />{c.addArgument}
                  </button>
                </fieldset>
                <label>
                  {c.workingDir}
                  <input value={cwd} placeholder="/path/to/workspace" onChange={e => setCwd(e.target.value)} spellCheck={false} />
                  <small>{c.workingDirHint}</small>
                </label>
                <fieldset className="tool-fields">
                  <legend>{c.envVars}</legend>
                  {envEntries.map((entry, i) => (
                    <div className="tool-entry" key={i} style={{ display: "grid", gridTemplateColumns: "1fr 1fr auto", gap: 6, alignItems: "center" }}>
                      <input
                        required
                        placeholder="ENV_NAME"
                        value={entry.key}
                        aria-label={c.envKey.replace("{n}", String(i + 1))}
                        spellCheck={false}
                        onChange={e => setEnvEntries(envEntries.map((old, n) => n === i ? { ...old, key: e.target.value } : old))}
                      />
                      <div className="secret-control">
                        <input
                          type={entry.visible ? "text" : "password"}
                          autoComplete="new-password"
                          value={entry.value}
                          aria-label={c.envValue.replace("{n}", String(i + 1))}
                          onChange={e => setEnvEntries(envEntries.map((old, n) => n === i ? { ...old, value: e.target.value } : old))}
                        />
                        <button
                          type="button"
                          className="secret-toggle"
                          aria-label={entry.visible ? c.hideValue : c.showValue}
                          title={entry.visible ? c.hideValue : c.showValue}
                          onClick={() => setEnvEntries(envEntries.map((old, n) => n === i ? { ...old, visible: !old.visible } : old))}
                        >
                          {entry.visible ? <EyeOff size={15} aria-hidden="true" /> : <Eye size={15} aria-hidden="true" />}
                        </button>
                      </div>
                      <button
                        className="icon-button"
                        type="button"
                        aria-label={c.removeEnvVar.replace("{n}", String(i + 1))}
                        onClick={() => setEnvEntries(envEntries.filter((_, n) => n !== i))}
                      >
                        <X />
                      </button>
                    </div>
                  ))}
                  <button className="button sm" type="button" onClick={() => setEnvEntries([...envEntries, { key: "", value: "", visible: true }])}>
                    <Plus />{c.addEnvVar}
                  </button>
                </fieldset>
              </>
            )}
            <fieldset className="tool-fields">
              <legend>{c.allowedTools}</legend>
              {tools.map((toolName, i) => (
                <div className="tool-entry" key={i}>
                  <textarea
                    required
                    rows={1}
                    value={toolName}
                    aria-label={c.toolName.replace("{n}", String(i + 1))}
                    spellCheck={false}
                    onChange={e => setTools(tools.map((old, n) => n === i ? e.target.value : old))}
                  />
                  <button
                    className="icon-button"
                    type="button"
                    disabled={tools.length === 1}
                    aria-label={c.removeTool.replace("{n}", String(i + 1))}
                    onClick={() => setTools(tools.filter((_, n) => n !== i))}
                  >
                    <X />
                  </button>
                </div>
              ))}
              <button className="button sm" type="button" onClick={() => setTools([...tools, ""])}>
                <Plus />{c.addTool}
              </button>
            </fieldset>
          </>
        )}

        {(kind === "providers" || (kind === "mcps" && mcpTransport === "http") || hasEndpoint) && (
          <div className="field-group">
            <label htmlFor={keyInputId}>{kind === "mcps" ? c.token : c.upstreamKey}</label>
            <div className="secret-control">
              <input
                id={keyInputId}
                type={secretVisible ? "text" : "password"}
                autoComplete="new-password"
                required={kind !== "mcps" && !keepCredential}
                disabled={clearToken}
                aria-describedby={row?.has_api_key || kind === "mcps" ? "key-hint" : undefined}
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
              <small id="key-hint">{kind === "mcps" ? c.newDestinationToken : c.newDestinationKey}</small>
            ) : kind === "mcps" ? (
              <small id="key-hint">{c.optionalToken}</small>
            ) : null}
            {headerPreview && <output aria-label={c.authHeader} className="endpoint-preview">{headerPreview}</output>}
          </div>
        )}

        {kind === "mcps" && mcpTransport === "http" && keepCredential && (
          <label className="checkbox">
            <input type="checkbox" checked={removeToken} onChange={e => setRemoveToken(e.target.checked)} />
            {c.removeToken}
          </label>
        )}
      </fieldset>
      {error && <p role="alert" className="form-error modal-form-error">{error}</p>}
      <footer className="modal-footer">
        <button type="button" className="button" disabled={busy} onClick={cancel}>{c.cancel}</button>
        <button type="submit" className="button primary" disabled={submitDisabled}>
          {customProvider ? (row ? c.save : c.addProvider) : createModel ? c.addEndpoint : c.save}
        </button>
      </footer>
    </form>
  );
}
