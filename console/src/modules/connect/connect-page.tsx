import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, Copy as CopyIcon, Play, Terminal, X } from "lucide-react";
import { listAgents, listResources, runProtocolTest, type AgentId, type ModelWorkload, type ProtocolTestResult } from "@/shared/api";
import { publicModelName } from "@/shared/catalog";
import { protocolById } from "@/shared/endpoints";
import type { Copy } from "@/shared/i18n";
import { QueryError } from "@/ui/query-error";
import { RefreshButton } from "@/ui/refresh-button";
import { Select } from "@/ui/select";
import { useToast } from "@/ui/toast-context";
import { AgentDialog, AgentLogo } from "./agent-dialog";
import { renderProtocolCurl, type GatewayProtocol } from "@/modules/connect/protocol-curl";

const AGENT_HINT_PATH: Record<AgentId, string> = {
  "claude-code": "~/.claude/settings.json",
  codex: "~/.codex/config.toml",
  antigravity: "~/.gemini/config/config.json",
  opencode: "~/.config/opencode/opencode.json",
};

function formatHomePath(raw: string | undefined, fallback: string): string {
  if (!raw) return fallback;
  return raw.replace(/^(?:\/Users\/[^/]+|\/home\/[^/]+|[A-Za-z]:\\Users\\[^\\]+)/, "~");
}

type ProtocolCategory = ModelWorkload | "mcp";

const CATEGORY_ORDER: ProtocolCategory[] = ["chat", "embedding", "decision", "mcp"];

const CATEGORY_PROTOCOLS: Record<ProtocolCategory, GatewayProtocol[]> = {
  chat: ["chat-completions", "responses", "messages", "generate-content", "interactions"],
  embedding: ["embeddings", "embed-content"],
  decision: ["systemone", "decisions", "gemini-decisions"],
  mcp: ["mcp"],
};

function workloadForProtocol(protocol: GatewayProtocol): ProtocolCategory {
  if (protocol === "mcp") return "mcp";
  if (protocol === "embeddings" || protocol === "embed-content") return "embedding";
  if (protocol === "systemone" || protocol === "decisions" || protocol === "gemini-decisions") {
    return "decision";
  }
  return "chat";
}

export function Connect({ c }: { c: Copy }) {
  const queryClient = useQueryClient();
  const notify = useToast();
  const [editingId, setEditingId] = useState<AgentId | null>(null);
  const [protocol, setProtocol] = useState<GatewayProtocol>("chat-completions");
  const [targetOverride, setTargetOverride] = useState<string>("");
  const [keyOverride, setKeyOverride] = useState<string>("");
  const [copiedEndpoint, setCopiedEndpoint] = useState(false);
  const [testState, setTestState] = useState<{
    scope: string;
    result?: ProtocolTestResult;
    error?: string;
  } | null>(null);

  const agentsQuery = useQuery({
    queryKey: ["console", "agents"],
    queryFn: ({ signal }) => listAgents(signal),
  });
  const modelsQuery = useQuery({
    queryKey: ["console", "list", "models"],
    queryFn: ({ signal }) => listResources("models", signal),
  });
  const mcpsQuery = useQuery({
    queryKey: ["console", "list", "mcps"],
    queryFn: ({ signal }) => listResources("mcps", signal),
  });
  const keysQuery = useQuery({
    queryKey: ["console", "list", "keys"],
    queryFn: ({ signal }) => listResources("keys", signal),
  });

  const origin = import.meta.env.DEV ? import.meta.env.DEV_GATEWAY_ORIGIN : window.location.origin;
  const models = useMemo(() => modelsQuery.data ?? [], [modelsQuery.data]);
  const mcps = useMemo(() => mcpsQuery.data ?? [], [mcpsQuery.data]);
  const keys = useMemo(() => keysQuery.data ?? [], [keysQuery.data]);

  const targetWorkload = workloadForProtocol(protocol);
  const targetChoices = useMemo(() => {
    if (targetWorkload === "mcp") {
      return mcps.map(m => m.id);
    }
    return models
      .filter(m => (m.type ?? "chat") === targetWorkload)
      .map(m => publicModelName(m));
  }, [mcps, models, targetWorkload]);

  const activeTarget = useMemo(() => {
    if (targetOverride && targetChoices.includes(targetOverride)) {
      return targetOverride;
    }
    if (targetChoices.length > 0) {
      return targetChoices[0];
    }
    return targetWorkload === "mcp" ? "your-service" : "your-model";
  }, [targetChoices, targetOverride, targetWorkload]);

  const activeKeyId = useMemo(() => {
    if (keyOverride && keys.some(k => k.id === keyOverride)) {
      return keyOverride;
    }
    return keys[0]?.id ?? "";
  }, [keyOverride, keys]);

  const testScope = `${protocol}:${activeTarget}:${activeKeyId}`;
  const visibleTest = testState?.scope === testScope ? testState : null;
  const activeCategory = workloadForProtocol(protocol);
  const categoryProtocols = CATEGORY_PROTOCOLS[activeCategory];

  function categoryLabel(cat: ProtocolCategory): string {
    if (cat === "chat") return c.typeChat;
    if (cat === "embedding") return c.typeEmbedding;
    if (cat === "decision") return c.typeDecision;
    return c.protocolMcp;
  }

  const testMutation = useMutation({
    mutationFn: () =>
      runProtocolTest({
        protocol,
        target: activeTarget,
        key_id: activeKeyId,
      }),
    onSuccess: result => {
      setTestState({ scope: testScope, result });
      void queryClient.invalidateQueries({ queryKey: ["console", "activity"] });
      void queryClient.invalidateQueries({ queryKey: ["console", "logs"] });
    },
    onError: err => {
      setTestState({
        scope: testScope,
        error: err instanceof Error ? err.message : String(err),
      });
    },
  });

  const snippet = renderProtocolCurl(protocol, origin, activeTarget);
  const activeAgent = agentsQuery.data?.find(a => a.id === editingId) ?? null;

  async function copyEndpoint() {
    try {
      await navigator.clipboard.writeText(snippet.endpoint);
      setCopiedEndpoint(true);
      notify(c.copied);
      window.setTimeout(() => setCopiedEndpoint(false), 1800);
    } catch {
      // Ignore clipboard permission errors in restricted contexts.
    }
  }

  return (
    <div className="page-wrap">
      <header className="page-heading">
        <div>
          <h1>{c.connectPageTitle}</h1>
          <p>{c.connectIntro}</p>
        </div>
        <div className="actions">
          <RefreshButton c={c} />
        </div>
      </header>

      <section className="connect-section" aria-label={c.localAgents}>
        <div className="section-head">
          <h2>{c.localAgents}</h2>
          <p>{c.localAgentsHint}</p>
        </div>

        {agentsQuery.isPending ? (
          <div className="card">
            <p className="loading" role="status">
              {c.loading}
            </p>
          </div>
        ) : agentsQuery.isError ? (
          <div className="card">
            <QueryError
              error={agentsQuery.error}
              retry={() => void agentsQuery.refetch()}
              c={c}
            />
          </div>
        ) : (
          <div className="agent-grid">
            {agentsQuery.data.map(agent => {
              const disabled = !agent.detected && !agent.connected;
              return (
                <article key={agent.id} className="card agent-card" aria-label={agent.name}>
                  <header className="agent-card-head">
                    <span className="agent-logo">
                      <AgentLogo id={agent.id} />
                    </span>
                    <div className="agent-title-group">
                      <h3>{agent.name}</h3>
                      <span className="agent-path mono">
                        {formatHomePath(agent.config_paths[0], AGENT_HINT_PATH[agent.id])}
                      </span>
                    </div>
                    <span
                      className={
                        "agent-status" +
                        (agent.connected
                          ? " connected"
                          : agent.detected
                            ? " detected"
                            : " undetected")
                      }
                    >
                      {agent.connected
                        ? c.agentConnected
                        : agent.detected
                          ? c.agentDetected
                          : c.agentNotDetected}
                    </span>
                  </header>

                  {agent.connected && (
                    <div className="agent-meta">
                      {agent.current_model && (
                        <span className="chip mono">{agent.current_model}</span>
                      )}
                      {agent.synced_mcps.length > 0 && (
                        <span className="chip">
                          {c.agentSyncedMcpsCount.replace(
                            "{n}",
                            String(agent.synced_mcps.length),
                          )}
                        </span>
                      )}
                      {agent.current_key_id && (
                        <span className="chip mono">{agent.current_key_id}</span>
                      )}
                    </div>
                  )}

                  <div className="agent-card-foot">
                    <button
                      type="button"
                      className={agent.connected ? "button sm" : "button primary sm"}
                      disabled={disabled}
                      onClick={() => setEditingId(agent.id)}
                    >
                      {agent.connected ? c.agentManage : c.agentConnect}
                    </button>
                  </div>
                </article>
              );
            })}
          </div>
        )}
      </section>

      <section className="card connect-protocols" aria-label={c.httpProtocols}>
        <div className="connect-top">
          <div className="connect-top-title">
            <h2>
              <Terminal />
              {c.httpProtocols}
            </h2>
            <small>{c.httpProtocolsHint}</small>
          </div>
          <div className="proto-cat-tabs" role="tablist" aria-label={c.protocolCategory}>
            {CATEGORY_ORDER.map(cat => (
              <button
                key={cat}
                type="button"
                role="tab"
                aria-selected={activeCategory === cat}
                className={"proto-cat-tab" + (activeCategory === cat ? " active" : "")}
                onClick={() => {
                  setProtocol(CATEGORY_PROTOCOLS[cat][0]);
                  setTargetOverride("");
                }}
              >
                {categoryLabel(cat)}
              </button>
            ))}
          </div>
        </div>

        <div className="proto-chips" role="tablist" aria-label={c.httpProtocols}>
          {categoryProtocols.map(pId => {
            const label = pId === "mcp" ? c.transportHttp : protocolById(pId).name;
            return (
              <button
                key={pId}
                type="button"
                role="tab"
                aria-selected={protocol === pId}
                className={"chip chip-action proto-pill" + (protocol === pId ? " active" : "")}
                onClick={() => {
                  setProtocol(pId);
                  setTargetOverride("");
                }}
              >
                {label}
              </button>
            );
          })}
        </div>

        <div className="protocol-url-bar">
          <span className="method-badge mono">POST</span>
          <code className="protocol-url-text mono">{snippet.endpoint}</code>
          <button type="button" className="button sm" onClick={() => void copyEndpoint()}>
            {copiedEndpoint ? <Check /> : <CopyIcon />}
            {copiedEndpoint ? c.copied : c.copyEndpointShort}
          </button>
        </div>

        <div className="protocol-toolbar">
          <div className="protocol-params">
            <div className="protocol-param">
              <span className="protocol-param-label">
                {targetWorkload === "mcp" ? c.targetServer : c.targetModel}
              </span>
              <div className="protocol-target-select">
                <Select
                  ariaLabel={targetWorkload === "mcp" ? c.targetServer : c.targetModel}
                  value={targetChoices.length > 0 ? activeTarget : ""}
                  options={
                    targetChoices.length > 0
                      ? targetChoices.map(value => ({ value, label: value }))
                      : [{ value: "", label: c.noResources }]
                  }
                  onChange={setTargetOverride}
                  disabled={targetChoices.length === 0}
                  searchable={targetChoices.length > 6}
                />
              </div>
            </div>
            <div className="protocol-param">
              <span className="protocol-param-label">{c.agentClientKey}</span>
              <div className="protocol-key-select">
                <Select
                  ariaLabel={c.agentClientKey}
                  value={activeKeyId}
                  options={
                    keys.length > 0
                      ? keys.map(k => ({ value: k.id, label: k.id }))
                      : [{ value: "", label: c.noResources }]
                  }
                  onChange={setKeyOverride}
                  disabled={keys.length === 0}
                />
              </div>
            </div>
          </div>
          <button
            type="button"
            className="button primary sm"
            disabled={testMutation.isPending || targetChoices.length === 0 || !activeKeyId}
            title={targetChoices.length === 0 ? c.noTargetForTest : undefined}
            onClick={() => testMutation.mutate()}
          >
            <Play />
            {testMutation.isPending ? c.sendingTest : c.sendTest}
          </button>
        </div>

        <div className="code-box">
          <div className="code-tabs">
            <span className="code-title">
              {protocol === "mcp" ? c.protocolMcp : protocolById(protocol).name} · cURL
            </span>
            <button
              type="button"
              className="icon-button sm copy-snip"
              aria-label={c.copySnippet}
              onClick={() => {
                navigator.clipboard
                  ?.writeText(snippet.text)
                  .then(() => notify(c.snippetCopied))
                  .catch(() => {});
              }}
            >
              <CopyIcon />
            </button>
          </div>
          <pre>{snippet.node}</pre>
        </div>

        {visibleTest && (
          <div className="protocol-test-panel">
            {visibleTest.error ? (
              <div className="protocol-test-error-row">
                <p className="form-error" role="alert">
                  {visibleTest.error}
                </p>
                <button
                  type="button"
                  className="icon-button sm"
                  aria-label={c.clearTest}
                  onClick={() => setTestState(null)}
                >
                  <X />
                </button>
              </div>
            ) : (
              visibleTest.result && (
                <>
                  <div className="protocol-test-head">
                    <span
                      className={
                        "test-status-badge mono " +
                        (visibleTest.result.status >= 200 && visibleTest.result.status < 300
                          ? "ok"
                          : "err")
                      }
                    >
                      HTTP {visibleTest.result.status}
                    </span>
                    <span className="test-duration mono">{visibleTest.result.duration_ms} ms</span>
                    <button
                      type="button"
                      className="button ghost sm test-clear-btn"
                      onClick={() => setTestState(null)}
                    >
                      {c.clearTest}
                    </button>
                  </div>
                  <div className="protocol-test-grid">
                    <div className="protocol-test-pane">
                      <div className="protocol-test-pane-head">
                        <span>{c.testRequest}</span>
                      </div>
                      <pre>
                        {`${visibleTest.result.method} ${visibleTest.result.url}\n${visibleTest.result.request_headers
                          .map(([k, v]) => `${k}: ${v}`)
                          .join("\n")}\n\n${visibleTest.result.request_body}`}
                      </pre>
                    </div>
                    <div className="protocol-test-pane">
                      <div className="protocol-test-pane-head">
                        <span>{c.testResponse}</span>
                        <button
                          type="button"
                          className="icon-button sm"
                          aria-label={c.copyResponse}
                          onClick={() => {
                            navigator.clipboard
                              ?.writeText(visibleTest.result!.response_body)
                              .then(() => notify(c.responseCopied))
                              .catch(() => {});
                          }}
                        >
                          <CopyIcon />
                        </button>
                      </div>
                      <pre>{visibleTest.result.response_body}</pre>
                      {visibleTest.result.truncated && (
                        <div className="test-truncated">{c.testTruncated}</div>
                      )}
                    </div>
                  </div>
                </>
              )
            )}
          </div>
        )}
      </section>

      {activeAgent && (
        <AgentDialog
          agent={activeAgent}
          models={models}
          mcps={mcps}
          keys={keys}
          c={c}
          onClose={() => setEditingId(null)}
        />
      )}
    </div>
  );
}
