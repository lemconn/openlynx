export interface RequestLog {
  id: number;
  timestamp_ms: number;
  duration_ms: number;
  kind: "model";
  status: number;
  outcome: string;
  model: string | null;
  protocol: string | null;
  usage_state: string | null;
  input_tokens: number | null;
  output_tokens: number | null;
  total_tokens: number | null;
  cache_read_tokens?: number | null;
  cache_write_tokens?: number | null;
  upstream_protocol?: string | null;
  upstream_status?: number | null;
  error_code?: string | null;
  error_detail?: string | null;
}

interface Summary {
  requests: number;
  requests_with_usage: number;
  total_tokens: number | null;
}

export type ResourceKind = "models" | "providers" | "mcps" | "keys";
export type ModelWorkload = "chat" | "embedding" | "decision";
export type McpTransport = "http" | "stdio";
export type ApiId =
  | "chat-completions"
  | "responses"
  | "messages"
  | "generate-content"
  | "interactions"
  | "embeddings"
  | "embed-content"
  | "systemone"
  | "decisions"
  | "gemini-decisions";

export interface Resource {
  id: string;
  alias?: string | null;
  type?: ModelWorkload | null;
  name?: string | null;
  api_base?: string | null;
  apis?: ApiId[];
  has_api_key?: boolean;
  has_url_query?: boolean;
  url?: string;
  transport?: McpTransport;
  command?: string;
  args?: string[];
  env?: Record<string, string>;
  cwd?: string | null;
  allowed_tools?: string[];
}

export interface ModelCost {
  input: number;
  output: number;
  cache_read?: number;
  cache_write?: number;
}

export interface CatalogModel {
  id: string;
  type?: ModelWorkload;
  apis?: ApiId[];
  context?: number;
  output?: number;
  reasoning?: boolean;
  tools?: boolean;
  vision?: boolean;
  cost?: ModelCost;
}

export type EndpointMode = "fixed" | "required" | "optional";

export interface CatalogProvider {
  id: string;
  name: string;
  featured?: boolean;
  endpoint_mode?: EndpointMode;
  base_url_placeholder?: string;
  doc?: string;
  key_env?: string;
  apis?: ApiId[];
  models: (CatalogModel | string)[];
}
interface Settings { log_retention_days: number }
export interface Session { password_set: boolean; authenticated: boolean }

export type AgentId = "claude-code" | "codex" | "antigravity" | "opencode";
export type UsageAgentId = AgentId | "cline" | "openclaw" | "deepseek-harness";

export interface AgentModelTiers {
  opus?: string | null;
  sonnet?: string | null;
  haiku?: string | null;
}

export interface AgentView {
  id: AgentId;
  name: string;
  detected: boolean;
  connected: boolean;
  binary_path: string | null;
  config_paths: string[];
  current_key_id: string | null;
  current_model: string | null;
  current_model_tiers?: AgentModelTiers | null;
  synced_mcps: string[];
}

export interface AgentConnectInput {
  key_id: string;
  model?: string | null;
  model_tiers?: AgentModelTiers;
  mcps: string[];
}

export interface AgentPreviewFile {
  path: string;
  content: string;
  exists: boolean;
}

export interface AgentPreview {
  agent: AgentId;
  files: AgentPreviewFile[];
}

export interface ProtocolTestInput {
  protocol: ApiId | "mcp";
  target: string;
  key_id: string;
}

export interface ProtocolTestResult {
  method: string;
  url: string;
  request_headers: [string, string][];
  request_body: string;
  status: number;
  duration_ms: number;
  response_body: string;
  truncated: boolean;
}

export const loginRequiredEvent = "openlynx:login-required";

export class ConsoleApiError extends Error {
  constructor(readonly status: number, readonly code: string | undefined, message: string) {
    super(message);
  }
}

async function send(path: string, init: RequestInit) {
  const response = await fetch("/console/api/v1/" + path, {
    ...init, headers: { Accept: "application/json", ...(init.body ? { "Content-Type": "application/json" } : {}) }, cache: "no-store",
  });
  if (!response.ok) {
    const body = await response.json().catch(() => null);
    const code = body?.error?.code;
    if (response.status === 401 && code === "login_required" && !init.signal?.aborted) {
      window.dispatchEvent(new Event(loginRequiredEvent));
    }
    throw new ConsoleApiError(response.status, code, body?.error?.message ?? code ?? ("HTTP " + response.status));
  }
  return response;
}

async function api<T>(path: string, init: RequestInit): Promise<T> {
  return (await send(path, init)).json();
}

function read<T>(path: string, signal: AbortSignal) {
  return api<T>(path, { signal });
}

export function getSession(signal: AbortSignal) {
  return read<Session>("session", signal);
}

export function signIn(password: string) {
  return api<Session>("session", { method: "POST", body: JSON.stringify({ password }) });
}

export async function signOut() {
  await send("session", { method: "DELETE" });
}

export async function savePassword(newPassword: string, currentPassword?: string) {
  await send("password", { method: "PUT", body: JSON.stringify({ new_password: newPassword, current_password: currentPassword }) });
}

export async function clearPassword(currentPassword: string) {
  await send("password/clear", { method: "POST", body: JSON.stringify({ current_password: currentPassword }) });
}

export function listResources(kind: ResourceKind, signal: AbortSignal) {
  return read<Resource[]>(kind, signal);
}

export const catalogKey = ["console", "catalog"] as const;

export function getCatalog(signal: AbortSignal) {
  return read<CatalogProvider[]>("provider-catalog", signal);
}

export async function getKeySecret(id: string, signal: AbortSignal) {
  const result = await api<{ key: string }>("key-secret", { method: "POST", body: JSON.stringify({ id }), signal });
  return result.key;
}

export function saveResource(kind: ResourceKind, previous: string | undefined, body: object) {
  const path = previous === undefined ? kind : kind + "/" + encodeURIComponent(previous);
  return api<Resource>(path, {
    method: previous === undefined ? "POST" : "PUT", body: JSON.stringify(body),
  });
}

export async function deleteResource(kind: ResourceKind, id: string) {
  await send(kind + "/" + encodeURIComponent(id), { method: "DELETE" });
}

export function getSettings(signal: AbortSignal) {
  return read<Settings>("settings", signal);
}

export function getVersion(signal: AbortSignal) {
  return read<{ version: string }>("version", signal);
}

export function saveSettings(days: number) {
  return api<Settings>("settings", { method: "PUT", body: JSON.stringify({ log_retention_days: days }) });
}

export async function getResources(signal: AbortSignal) {
  const [models, providers, keys] = await Promise.all(
    ["models", "providers", "keys"].map(path => read<Resource[]>(path, signal)),
  );
  const first = models[0];
  const firstPublic = first ? (first.alias ?? (first.id.includes("/") ? first.id.slice(first.id.indexOf("/") + 1) : first.id)) : null;
  return {
    models: models.length,
    firstModel: firstPublic,
    providers: providers.length,
    keys: keys.length,
  };
}

export function getLogs(limit: number, before: number | undefined, signal: AbortSignal) {
  const params = new URLSearchParams({ kind: "model", limit: String(limit) });
  if (before !== undefined) params.set("before", String(before));
  return read<RequestLog[]>("logs?" + params, signal);
}

export async function getActivity(signal: AbortSignal) {
  const [summary, settings, recent] = await Promise.all([
    read<Summary>("logs/summary?kind=model", signal),
    getSettings(signal),
    getLogs(4, undefined, signal),
  ]);
  return { summary, days: settings.log_retention_days, recent };
}

export function listAgents(signal: AbortSignal) {
  return read<AgentView[]>("agents", signal);
}

export function previewAgentConnect(id: AgentId, body: AgentConnectInput, signal: AbortSignal) {
  return api<AgentPreview>("agents/" + encodeURIComponent(id) + "/preview", {
    method: "POST",
    body: JSON.stringify(body),
    signal,
  });
}

export function connectAgent(id: AgentId, body: AgentConnectInput) {
  return api<AgentView>("agents/" + encodeURIComponent(id) + "/connect", {
    method: "POST",
    body: JSON.stringify(body),
  });
}

export function disconnectAgent(id: AgentId) {
  return api<AgentView>("agents/" + encodeURIComponent(id) + "/disconnect", {
    method: "POST",
  });
}

export function runProtocolTest(body: ProtocolTestInput, signal?: AbortSignal) {
  return api<ProtocolTestResult>("protocol-test", {
    method: "POST",
    body: JSON.stringify(body),
    signal,
  });
}

export type UsageWindow = "7d" | "30d" | "month" | "all";

export interface UsageSummary {
  turns: number;
  active_days: number;
  uncached_input_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  output_tokens: number;
  total_tokens: number;
  cache_hit_rate: number;
  estimated_cost_usd: number;
}

export interface DailyUsagePoint {
  date: string;
  turns: number;
  uncached_input_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  output_tokens: number;
  total_tokens: number;
  estimated_cost_usd: number;
}

export interface AgentUsageBreakdown {
  id: UsageAgentId;
  name: string;
  turns: number;
  uncached_input_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  output_tokens: number;
  total_tokens: number;
  cache_hit_rate: number;
  estimated_cost_usd: number;
}

export interface ModelUsageBreakdown {
  model: string;
  turns: number;
  uncached_input_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  output_tokens: number;
  total_tokens: number;
  cache_hit_rate: number;
  estimated_cost_usd: number;
  priced: boolean;
}

export interface LocalUsageReport {
  window: UsageWindow;
  agent: UsageAgentId | null;
  detected_agents: UsageAgentId[];
  summary: UsageSummary;
  daily: DailyUsagePoint[];
  by_agent: AgentUsageBreakdown[];
  by_model: ModelUsageBreakdown[];
  unpriced_models: string[];
}

export interface GatewayUsageSummary {
  requests: number;
  succeeded: number;
  requests_with_usage: number;
  mcp_requests: number;
  active_days: number;
  uncached_input_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  output_tokens: number;
  total_tokens: number;
  cache_hit_rate: number;
  estimated_cost_usd: number;
}

export interface GatewayUsageReport {
  window: UsageWindow;
  summary: GatewayUsageSummary;
  daily: DailyUsagePoint[];
  by_model: ModelUsageBreakdown[];
  unpriced_models: string[];
}

function localUtcOffsetMinutes() {
  return -new Date().getTimezoneOffset();
}

export function getLocalUsage(window: UsageWindow, agent: UsageAgentId | null, signal: AbortSignal) {
  const params = new URLSearchParams({
    window,
    utc_offset_minutes: String(localUtcOffsetMinutes()),
  });
  if (agent) params.set("agent", agent);
  return read<LocalUsageReport>("usage/agents?" + params, signal);
}

export function getGatewayUsage(window: UsageWindow, signal: AbortSignal) {
  const params = new URLSearchParams({
    window,
    utc_offset_minutes: String(localUtcOffsetMinutes()),
  });
  return read<GatewayUsageReport>("usage/gateway?" + params, signal);
}
