import type { ApiId, CatalogModel, CatalogProvider, EndpointMode, ModelWorkload, Resource, ResourceKind } from "@/shared/api";
import type { Copy } from "@/shared/i18n";
import { detectProtocol, protocolDisplayName, resolveProviderEndpoints } from "@/shared/endpoints";

export function modelName(id: string) {
  const slash = id.indexOf("/");
  return { provider: slash < 0 ? "openlynx" : id.slice(0, slash), name: id.slice(slash + 1) };
}

export function publicModelName(row: Pick<Resource, "id" | "alias">) {
  return row.alias?.trim() || modelName(row.id).name;
}

export function sameOrigin(saved: string | null | undefined, next: string | undefined) {
  if (!saved || !next) return false;
  try { return new URL(saved).origin === new URL(next).origin; }
  catch { return false; }
}

export function generateCustomProviderId(existing: ProviderOption[]) {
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

export function isGeneratedCustomId(id: string) {
  return /^openlynx-[0-9a-f]{8}$/.test(id);
}

export function normalizeCatalogModel(entry: string | CatalogModel): CatalogModel {
  return typeof entry === "string" ? { id: entry, type: "chat" } : entry;
}

export function formatContextLimit(tokens?: number): string | null {
  if (!tokens || tokens <= 0) return null;
  if (tokens >= 1_000_000) {
    const m = tokens / 1_000_000;
    return (Number.isInteger(m) || Math.abs(m - Math.round(m)) < 0.05 ? Math.round(m) : m.toFixed(1)) + "M";
  }
  if (tokens >= 1_000) {
    return Math.round(tokens / 1_000) + "K";
  }
  return String(tokens);
}

export interface NormalizedCatalogProvider {
  id: string;
  name: string;
  featured: boolean;
  endpoint_mode: EndpointMode;
  base_url_placeholder?: string;
  doc?: string;
  key_env?: string;
  apis: ApiId[];
  models: CatalogModel[];
}

export interface ProviderOption {
  id: string;
  name: string;
  catalog?: NormalizedCatalogProvider;
  credential?: Resource;
  addedModels: string[];
}

export function isCustomProvider(provider: ProviderOption): boolean {
  return !provider.catalog;
}

export function providerLabel(provider: ProviderOption) {
  return isCustomProvider(provider) && provider.credential?.api_base && !isGeneratedCustomId(provider.id) && provider.name !== provider.id
    ? `${provider.name} (${provider.id})`
    : provider.name;
}

export function providerOptions(catalog: CatalogProvider[], credentials: Resource[], models: Resource[]) {
  const options = new Map<string, ProviderOption>();
  for (const item of catalog) {
    options.set(item.id, {
      id: item.id,
      name: item.name,
      catalog: {
        id: item.id,
        name: item.name,
        featured: Boolean(item.featured),
        endpoint_mode: item.endpoint_mode ?? "fixed",
        base_url_placeholder: item.base_url_placeholder,
        doc: item.doc,
        key_env: item.key_env,
        apis: item.apis ?? [],
        models: item.models.map(normalizeCatalogModel),
      },
      addedModels: [],
    });
  }
  for (const credential of credentials) {
    const option = options.get(credential.id);
    if (option) option.credential = credential;
    else {
      const name = (credential.api_base && credential.name?.trim()) || credential.id;
      options.set(credential.id, { id: credential.id, name, credential, addedModels: [] });
    }
  }
  for (const model of models) {
    const { provider, name } = modelName(model.id);
    options.get(provider)?.addedModels.push(name);
  }
  return [...options.values()].sort((a, b) => Number(Boolean(b.credential)) - Number(Boolean(a.credential)));
}

export function providerProtocols(provider: ProviderOption): ApiId[] {
  if (provider.catalog?.apis.length) return provider.catalog.apis;
  if (provider.credential?.apis?.length) return provider.credential.apis;
  const detected = provider.credential?.api_base ? detectProtocol(provider.credential.api_base)?.id : undefined;
  return detected ? [detected] : ["chat-completions"];
}

export function apiWorkload(api: ApiId): ModelWorkload {
  if (api === "embeddings" || api === "embed-content") return "embedding";
  if (api === "systemone" || api === "decisions" || api === "gemini-decisions") return "decision";
  return "chat";
}

export function providerWorkloads(provider: ProviderOption): ModelWorkload[] {
  const seen = new Set<ModelWorkload>();
  for (const api of providerProtocols(provider)) {
    seen.add(apiWorkload(api));
  }
  return (["chat", "embedding", "decision"] as const).filter(kind => seen.has(kind));
}

export function providerSupportsBothWorkloads(provider: ProviderOption): boolean {
  return providerWorkloads(provider).length > 1;
}

export function resolveModelWorkload(row: Resource, providers: ProviderOption[]): ModelWorkload {
  const { provider, name } = modelName(row.id);
  if (provider === "openlynx" && row.api_base) {
    const detected = detectProtocol(row.api_base)?.id;
    return detected ? apiWorkload(detected) : "chat";
  }
  if (row.type === "embedding" || row.type === "chat" || row.type === "decision") return row.type;
  const option = providers.find(p => p.id === provider);
  const lookup = provider === "google" || provider === "google-vertex" ? name.replace(/^models\//, "") : name;
  const catalogModel = option?.catalog?.models.find(m => m.id === lookup);
  if (catalogModel?.type) return catalogModel.type;
  if (option) {
    const kinds = providerWorkloads(option);
    if (kinds.length === 1) return kinds[0];
  }
  return "chat";
}

interface ResourceView {
  title: string;
  subtitle: string;
  columns: (string | string[])[];
  details: [string, string | string[]][];
}

export function modelCapabilitiesList(model: CatalogModel | undefined, c: Copy): string[] {
  if (!model) return [];
  const tags: string[] = [];
  if (model.type === "embedding") tags.push(c.capEmbedding);
  if (model.type === "decision") tags.push(c.capDecision);
  const ctx = formatContextLimit(model.context);
  if (ctx) tags.push(ctx);
  if (model.reasoning) tags.push(c.capReasoning);
  if (model.vision) tags.push(c.capVision);
  if (model.tools) tags.push(c.capTools);
  return tags;
}

export interface ModelSpecTag {
  label: string;
  mono?: boolean;
}

export type ModelRowSpec =
  | { kind: "endpoint"; url: string }
  | { kind: "tags"; tags: ModelSpecTag[] };

export function resolveModelRowSpec(row: Resource, providers: ProviderOption[], c: Copy): ModelRowSpec {
  if (row.api_base) {
    return { kind: "endpoint", url: row.api_base };
  }
  const { provider, name } = modelName(row.id);
  const providerOption = providers.find(p => p.id === provider);
  const lookup = provider === "google" || provider === "google-vertex" ? name.replace(/^models\//, "") : name;
  const catalogModel = providerOption?.catalog?.models.find(m => m.id === lookup);
  if (catalogModel) {
    const tags: ModelSpecTag[] = [];
    const ctx = formatContextLimit(catalogModel.context);
    if (ctx) tags.push({ label: ctx, mono: true });
    if (catalogModel.reasoning) tags.push({ label: c.capReasoning });
    if (catalogModel.vision) tags.push({ label: c.capVision });
    if (catalogModel.tools) tags.push({ label: c.capTools });
    if (tags.length > 0) return { kind: "tags", tags };
  }
  const workload = resolveModelWorkload(row, providers);
  const allApis = providerOption ? providerProtocols(providerOption) : (["chat-completions"] as ApiId[]);
  const matching = allApis.filter(api => apiWorkload(api) === workload);
  const apis = matching.length ? matching : allApis;
  return { kind: "tags", tags: apis.map(api => ({ label: protocolDisplayName(api) })) };
}

export function viewResource(kind: ResourceKind, row: Resource, providers: ProviderOption[], c: Copy): ResourceView {
  if (kind === "models") {
    const { provider, name } = modelName(row.id);
    const title = publicModelName(row);
    const custom = provider === "openlynx";
    const providerOption = providers.find(p => p.id === provider);
    const source = custom ? c.custom : providerOption?.name ?? provider;
    const lookup = provider === "google" || provider === "google-vertex" ? name.replace(/^models\//, "") : name;
    const catalogModel = providerOption?.catalog?.models.find(m => m.id === lookup);
    const caps = modelCapabilitiesList(catalogModel, c);
    const workload = resolveModelWorkload(row, providers);
    const workloadLabel =
      workload === "embedding" ? c.typeEmbedding : workload === "decision" ? c.typeDecision : c.typeChat;
    const details: ResourceView["details"] = [
      [c.publicName, title],
      [c.upstreamModel, name],
      [c.modelType, workloadLabel],
      [c.source, source],
      [c.upstreamEndpoint, row.api_base ?? c.inherited],
      [c.upstreamKey, custom ? c.configured : (providerOption?.credential ? c.inherited : c.needsKeyBadge)],
    ];
    if (caps.length) details.push([c.capabilities, caps]);
    return { title, subtitle: row.id, columns: [workloadLabel, row.api_base ?? c.inherited], details };
  }
  if (kind === "providers") {
    const provider = providers.find(p => p.id === row.id);
    const added = provider?.addedModels ?? [];
    const details: ResourceView["details"] = [[c.providerId, row.id]];
    if (row.api_base) {
      const endpoints = row.apis?.length ? resolveProviderEndpoints(row.api_base, row.apis) : [row.api_base];
      details.push([c.upstreamEndpoint, endpoints.length > 1 ? endpoints : (endpoints[0] ?? row.api_base)]);
    }
    details.push([c.upstreamKey, c.configured], [c.addedModels, added.length ? added : c.modelsAdded(0)]);
    if (provider?.catalog) {
      details.push([
        c.availableModels,
        provider.catalog.models.length ? provider.catalog.models.map(m => m.id) : "—",
      ]);
    }
    return { title: provider?.name ?? row.id, subtitle: row.id, columns: [c.configured, added], details };
  }
  if (kind === "mcps") {
    const endpoint = "/mcp/" + encodeURIComponent(row.id);
    const tools = row.allowed_tools ?? [];
    const isStdio = row.transport === "stdio" || Boolean(row.command);
    if (isStdio) {
      const args = row.args ?? [];
      const commandLine = [row.command ?? "", ...args].filter(Boolean).join(" ") || "—";
      const details: ResourceView["details"] = [
        [c.serverId, row.id],
        [c.endpoint, endpoint],
        [c.transport, c.transportStdio],
        [c.command, row.command ?? "—"],
      ];
      if (args.length) details.push([c.arguments, args]);
      if (row.cwd) details.push([c.workingDir, row.cwd]);
      details.push([c.allowedTools, tools]);
      return { title: row.id, subtitle: endpoint, columns: [String(tools.length), commandLine], details };
    }
    return { title: row.id, subtitle: endpoint, columns: [String(tools.length), row.url ?? "—"],
      details: [[c.serverId, row.id], [c.endpoint, endpoint], [c.upstreamUrl, row.url ?? "—"],
        [c.transport, c.transportHttp], [c.allowedTools, tools], [c.token, row.has_api_key ? c.configured : c.noToken]] };
  }
  return { title: row.id, subtitle: "", columns: [c.gatewayApis, c.hidden],
    details: [[c.keyId, row.id], [c.keyAccess, c.gatewayApis], [c.clientKey, c.hidden]] };
}
