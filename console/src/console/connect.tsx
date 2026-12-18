import { useMemo, useState, type FormEvent } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Check,
  ChevronDown,
  ChevronRight,
  Copy as CopyIcon,
  Play,
  Terminal,
  Unplug,
  X,
} from "lucide-react";
import { Link } from "react-router-dom";
import antigravityIconUrl from "../assets/icons/antigravity.svg?url";
import claudeIconUrl from "../assets/icons/claude.svg?url";
import {
  connectAgent,
  disconnectAgent,
  listAgents,
  listResources,
  previewAgentConnect,
  runProtocolTest,
  type AgentId,
  type AgentView,
  type ModelWorkload,
  type ProtocolTestResult,
  type Resource,
} from "./api";
import type { Copy } from "./copy";
import { Dialog } from "./dialog";
import { protocolById } from "./provider-endpoints";
import { renderProtocolCurl, type GatewayProtocol } from "./protocol-curl";
import { RefreshButton } from "./refresh-button";
import { QueryError } from "./request-logs";
import { publicModelName } from "./resource-fields";
import { Select, type SelectOption } from "./select";
import { useToast } from "./toast-context";

function AgentLogo({ id }: { id: AgentId }) {
  if (id === "claude-code") {
    return <img src={claudeIconUrl} alt="" aria-hidden="true" className="agent-logo-img" />;
  }
  if (id === "antigravity") {
    return <img src={antigravityIconUrl} alt="" aria-hidden="true" className="agent-logo-img" />;
  }
  if (id === "codex") {
    return (
      <svg viewBox="0 0 40 40" aria-hidden="true" fill="currentColor">
        <path d="M32.8377 17.282C33.2127 16.25 33.3072 15.218 33.2127 14.1875C33.1197 13.1571 32.7447 12.1251 32.2752 11.1876C31.4322 9.78209 30.2127 8.6571 28.8072 8.0001C27.3072 7.34461 25.7127 7.15711 24.1197 7.53211C23.3698 6.78212 22.5253 6.12512 21.5878 5.65713C20.6503 5.18913 19.5253 5.00013 18.4948 5.00013C16.8851 4.99074 15.3125 5.48246 13.9948 6.40712C12.6824 7.34311 11.7449 8.6571 11.2754 10.1571C10.1504 10.4376 9.21289 10.9071 8.27539 11.4696C7.4324 12.1251 6.77541 12.9696 6.21291 13.8126C5.36992 15.2195 5.08792 16.8125 5.27542 18.407C5.46399 19.9968 6.11605 21.496 7.1504 22.718C6.79608 23.7086 6.66795 24.7659 6.77541 25.8124C6.86991 26.8444 7.2449 27.8749 7.7129 28.8124C8.55739 30.2194 9.77538 31.3444 11.1824 31.9999C12.6824 32.6569 14.2753 32.8444 15.8698 32.4694C16.6198 33.2194 17.4628 33.8749 18.4003 34.3444C19.3378 34.8139 20.4628 34.9999 21.4948 34.9999C23.1043 35.0097 24.6769 34.5185 25.9947 33.5944C27.3072 32.6569 28.2447 31.3444 28.7127 29.8444C29.7719 29.6432 30.7682 29.1934 31.6197 28.5319C32.4627 27.8749 33.2127 27.1249 33.6822 26.1874C34.5251 24.7819 34.8071 23.1875 34.6196 21.5945C34.4322 20 33.8697 18.5015 32.8377 17.282ZM21.5878 33.0304C20.0878 33.0304 18.9628 32.5609 17.9323 31.7179C17.9323 31.7179 18.0253 31.6234 18.1198 31.6234L24.1197 28.1554C24.2862 28.0803 24.4196 27.9469 24.4947 27.7804C24.5698 27.636 24.6021 27.4731 24.5877 27.3109V18.875L27.1197 20.375V27.3124C27.1455 28.0547 27.0215 28.7945 26.755 29.4878C26.4885 30.181 26.085 30.8134 25.5687 31.3473C25.0523 31.8811 24.4337 32.3054 23.7497 32.5949C23.0658 32.8843 22.3305 33.0314 21.5878 33.0304ZM9.49488 27.8749C8.83789 26.7499 8.55739 25.4374 8.83789 24.125C8.83789 24.125 8.93239 24.2195 9.02539 24.2195L15.0253 27.6874C15.1693 27.7638 15.3325 27.7966 15.4948 27.7819C15.6823 27.7819 15.8698 27.7819 15.9628 27.6874L23.2753 23.4695V26.3749L17.1823 29.9374C16.5506 30.3042 15.8527 30.5427 15.1287 30.6393C14.4046 30.7358 13.6686 30.6884 12.9629 30.4999C11.4629 30.1249 10.2449 29.1874 9.49488 27.8749ZM7.9004 14.8445C8.56239 13.7234 9.58826 12.8627 10.8074 12.4056V19.532C10.8074 19.718 10.8074 19.907 10.9004 20C10.9755 20.1665 11.1089 20.2998 11.2754 20.375L18.5878 24.5944L16.0573 26.0944L10.0574 22.625C9.41842 22.2639 8.85742 21.7797 8.40684 21.2004C7.95627 20.6211 7.62506 19.9582 7.4324 19.25C7.05741 17.8445 7.1504 16.157 7.9004 14.8445ZM28.6197 19.625L21.3073 15.407L23.8377 13.9071L29.8377 17.375C30.7752 17.9375 31.5252 18.6875 31.9947 19.625C32.4642 20.5625 32.7447 21.5945 32.6502 22.7195C32.5603 23.7755 32.1699 24.7837 31.5252 25.6249C30.8697 26.4694 30.0252 27.1249 28.9947 27.4999V20.375C28.9947 20.1875 28.9947 20 28.9002 19.907C28.9002 19.907 28.8072 19.718 28.6197 19.625ZM31.1502 15.875C31.1502 15.875 31.0572 15.782 30.9627 15.782L24.9627 12.3126C24.7752 12.2196 24.6822 12.2196 24.4947 12.2196C24.3072 12.2196 24.1197 12.2196 24.0252 12.3126L16.7128 16.532V13.6251L22.8073 10.0626C23.7448 9.50009 24.7752 9.31259 25.9002 9.31259C26.9322 9.31259 27.9627 9.68759 28.9002 10.3446C29.7447 11.0001 30.4947 11.8446 30.8697 12.7821C31.2447 13.7196 31.3377 14.8445 31.1502 15.875ZM15.4003 21.125L12.8699 19.625V12.5946C12.8699 11.5626 13.1503 10.4376 13.7128 9.59459C14.2753 8.6571 15.1198 8.0001 16.0573 7.53211C17.0127 7.05249 18.0956 6.88812 19.1503 7.06261C20.1823 7.15711 21.2128 7.62511 22.0573 8.2821C22.0573 8.2821 21.9628 8.3751 21.8698 8.3751L15.8698 11.8446C15.7033 11.9197 15.57 12.0531 15.4948 12.2196C15.4003 12.4071 15.4003 12.5001 15.4003 12.6876V21.125ZM16.7128 18.125L19.9948 16.25L23.2753 18.125V21.875L19.9948 23.75L16.7128 21.875V18.125Z" />
      </svg>
    );
  }
  return (
    <svg viewBox="0 0 240 300" aria-hidden="true" fill="none">
      <path d="M180 240H60V120H180V240Z" fill="currentColor" fillOpacity="0.28" />
      <path d="M180 60H60V240H180V60ZM240 300H0V0H240V300Z" fill="currentColor" />
    </svg>
  );
}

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

function AgentDialog({
  agent,
  models,
  mcps,
  keys,
  c,
  onClose,
}: {
  agent: AgentView;
  models: Resource[];
  mcps: Resource[];
  keys: Resource[];
  c: Copy;
  onClose: () => void;
}) {
  const queryClient = useQueryClient();
  const notify = useToast();

  const chatModels = useMemo(
    () =>
      models
        .filter(m => (m.type ?? "chat") === "chat")
        .map(m => publicModelName(m)),
    [models],
  );

  const defaultKeyId = useMemo(() => {
    if (agent.current_key_id && keys.some(k => k.id === agent.current_key_id)) {
      return agent.current_key_id;
    }
    return keys[0]?.id ?? "default";
  }, [agent.current_key_id, keys]);

  const initialModel = useMemo(() => {
    if (agent.connected) {
      return agent.current_model && chatModels.includes(agent.current_model)
        ? agent.current_model
        : "";
    }
    return chatModels[0] ?? "";
  }, [agent.connected, agent.current_model, chatModels]);

  const initialTier = (saved?: string | null) =>
    saved && chatModels.includes(saved) && saved !== initialModel ? saved : "";

  const initialOpus = initialTier(agent.current_model_tiers?.opus);
  const initialSonnet = initialTier(agent.current_model_tiers?.sonnet);
  const initialHaiku = initialTier(agent.current_model_tiers?.haiku);

  const [keyId, setKeyId] = useState(defaultKeyId);
  const [selectedModel, setSelectedModel] = useState(initialModel);
  const [opusModel, setOpusModel] = useState(initialOpus);
  const [sonnetModel, setSonnetModel] = useState(initialSonnet);
  const [haikuModel, setHaikuModel] = useState(initialHaiku);
  const [showTiers, setShowTiers] = useState(
    Boolean(initialOpus || initialSonnet || initialHaiku),
  );
  const [selectedMcps, setSelectedMcps] = useState<string[]>(() =>
    agent.synced_mcps.filter(id => mcps.some(m => m.id === id)),
  );
  const [error, setError] = useState<string | null>(null);

  const isClaude = agent.id === "claude-code";
  const effectiveTiers = useMemo(
    () =>
      isClaude && selectedModel
        ? {
            opus: opusModel || null,
            sonnet: sonnetModel || null,
            haiku: haikuModel || null,
          }
        : undefined,
    [haikuModel, isClaude, opusModel, selectedModel, sonnetModel],
  );
  const activeTierCount = [opusModel, sonnetModel, haikuModel].filter(Boolean).length;

  const canPreview = Boolean(keyId) && (Boolean(selectedModel) || selectedMcps.length > 0);

  const previewQuery = useQuery({
    queryKey: [
      "console",
      "agents",
      "preview",
      agent.id,
      keyId,
      selectedModel || null,
      effectiveTiers?.opus ?? null,
      effectiveTiers?.sonnet ?? null,
      effectiveTiers?.haiku ?? null,
      selectedMcps,
    ],
    queryFn: ({ signal }) =>
      previewAgentConnect(
        agent.id,
        {
          key_id: keyId,
          model: selectedModel || null,
          model_tiers: effectiveTiers,
          mcps: selectedMcps,
        },
        signal,
      ),
    enabled: canPreview,
  });

  const connectMutation = useMutation({
    mutationFn: () =>
      connectAgent(agent.id, {
        key_id: keyId,
        model: selectedModel || null,
        model_tiers: effectiveTiers,
        mcps: selectedMcps,
      }),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["console", "agents"] });
      notify(c.agentConnectedToast.replace("{name}", agent.name));
      onClose();
    },
    onError: err => {
      setError(err instanceof Error ? err.message : String(err));
    },
  });

  const disconnectMutation = useMutation({
    mutationFn: () => disconnectAgent(agent.id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["console", "agents"] });
      notify(c.agentDisconnected.replace("{name}", agent.name));
      onClose();
    },
    onError: err => {
      setError(err instanceof Error ? err.message : String(err));
    },
  });

  const busy = connectMutation.isPending || disconnectMutation.isPending;

  function toggleMcp(id: string) {
    setSelectedMcps(prev =>
      prev.includes(id) ? prev.filter(item => item !== id) : [...prev, id],
    );
  }

  function handleSubmit(event: FormEvent) {
    event.preventDefault();
    if (!canPreview) {
      setError(c.agentNoTargetSelected);
      return;
    }
    setError(null);
    connectMutation.mutate();
  }

  const keyOptions: SelectOption[] = keys.map(k => ({ value: k.id, label: k.id }));
  const modelOptions: SelectOption[] = [
    { value: "", label: c.agentModelNone },
    ...chatModels.map(name => ({ value: name, label: name })),
  ];
  const tierOptions: SelectOption[] = [
    { value: "", label: c.agentTierInherit },
    ...chatModels.map(name => ({ value: name, label: name })),
  ];

  return (
    <Dialog
      title={`${agent.connected ? c.agentManage : c.agentConnect} ${agent.name}`}
      closeLabel={c.close}
      onClose={onClose}
      busy={busy}
      layout="picker"
      icon={
        <span className="agent-logo sm">
          <AgentLogo id={agent.id} />
        </span>
      }
    >
      <form className="agent-form" onSubmit={handleSubmit}>
        <div className="field">
          <label htmlFor="agent-key-select" className="field-label">
            {c.agentClientKey}
          </label>
          <Select
            id="agent-key-select"
            ariaLabel={c.agentClientKey}
            value={keyId}
            options={keyOptions}
            onChange={setKeyId}
            disabled={busy || keyOptions.length === 0}
          />
        </div>

        <div className="field">
          <label htmlFor="agent-model-select" className="field-label">
            {c.agentDefaultModel}
          </label>
          {chatModels.length > 0 ? (
            <>
              <Select
                id="agent-model-select"
                ariaLabel={c.agentDefaultModel}
                value={selectedModel}
                options={modelOptions}
                onChange={setSelectedModel}
                disabled={busy}
                searchable={modelOptions.length > 6}
              />
              {!selectedModel && <p className="field-hint">{c.agentModelNoneHint}</p>}
            </>
          ) : (
            <p className="field-hint">
              {c.agentNoChatModels}{" "}
              <Link to="/models" onClick={onClose}>
                {c.agentAddModelsLink}
              </Link>
            </p>
          )}
          {isClaude && selectedModel && (
            <div className="tier-section">
              <button
                type="button"
                className="tier-toggle"
                aria-expanded={showTiers}
                onClick={() => setShowTiers(prev => !prev)}
              >
                {showTiers ? <ChevronDown /> : <ChevronRight />}
                <span>{c.agentCustomizeTiers}</span>
                {activeTierCount > 0 && (
                  <span className="chip mono tier-count">{activeTierCount}</span>
                )}
              </button>
              {showTiers && (
                <div className="tier-grid">
                  <div className="tier-row">
                    <label htmlFor="agent-tier-opus" className="tier-label">
                      {c.agentTierOpus}
                    </label>
                    <Select
                      id="agent-tier-opus"
                      ariaLabel={c.agentTierOpus}
                      value={opusModel}
                      options={tierOptions}
                      onChange={setOpusModel}
                      disabled={busy}
                      searchable={tierOptions.length > 6}
                    />
                  </div>
                  <div className="tier-row">
                    <label htmlFor="agent-tier-sonnet" className="tier-label">
                      {c.agentTierSonnet}
                    </label>
                    <Select
                      id="agent-tier-sonnet"
                      ariaLabel={c.agentTierSonnet}
                      value={sonnetModel}
                      options={tierOptions}
                      onChange={setSonnetModel}
                      disabled={busy}
                      searchable={tierOptions.length > 6}
                    />
                  </div>
                  <div className="tier-row">
                    <label htmlFor="agent-tier-haiku" className="tier-label">
                      {c.agentTierHaiku}
                    </label>
                    <Select
                      id="agent-tier-haiku"
                      ariaLabel={c.agentTierHaiku}
                      value={haikuModel}
                      options={tierOptions}
                      onChange={setHaikuModel}
                      disabled={busy}
                      searchable={tierOptions.length > 6}
                    />
                  </div>
                </div>
              )}
            </div>
          )}
          {agent.id === "opencode" && selectedModel && (
            <p className="field-hint">{c.agentNoteOpenCode}</p>
          )}
          {agent.id === "antigravity" && selectedModel && (
            <p className="field-hint">{c.agentNoteAntigravity}</p>
          )}
        </div>

        <div className="field">
          <span className="field-label">{c.agentMcpServers}</span>
          {mcps.length > 0 ? (
            <div className="mcp-check-list" role="group" aria-label={c.agentMcpServers}>
              {mcps.map(mcp => (
                <label key={mcp.id} className="check-row mcp-check-item">
                  <input
                    type="checkbox"
                    checked={selectedMcps.includes(mcp.id)}
                    disabled={busy}
                    onChange={() => toggleMcp(mcp.id)}
                  />
                  <span className="mono">{mcp.id}</span>
                </label>
              ))}
            </div>
          ) : (
            <p className="field-hint">
              {c.agentNoMcps}{" "}
              <Link to="/mcps" onClick={onClose}>
                {c.agentAddMcpsLink}
              </Link>
            </p>
          )}
        </div>

        <div className="field">
          <span className="field-label">{c.agentPreview}</span>
          {!canPreview ? (
            <p className="field-hint">{c.agentPreviewEmpty}</p>
          ) : previewQuery.isPending ? (
            <p className="field-hint">{c.agentPreviewLoading}</p>
          ) : previewQuery.isError ? (
            <p className="form-error" role="alert">
              {previewQuery.error instanceof Error
                ? previewQuery.error.message
                : String(previewQuery.error)}
            </p>
          ) : (
            <div className="preview-files">
              {previewQuery.data.files.map(file => (
                <div key={file.path} className="preview-file">
                  <div className="preview-file-path mono">{file.path}</div>
                  <pre>{file.content}</pre>
                </div>
              ))}
            </div>
          )}
        </div>

        {error && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}

        <div className="dialog-actions agent-dialog-actions">
          {agent.connected && (
            <button
              type="button"
              className="button danger-ghost"
              disabled={busy}
              onClick={() => {
                setError(null);
                disconnectMutation.mutate();
              }}
            >
              <Unplug />
              {c.agentDisconnect}
            </button>
          )}
          <div className="dialog-actions-right">
            <button type="button" className="button ghost" disabled={busy} onClick={onClose}>
              {c.cancel}
            </button>
            <button type="submit" className="button primary" disabled={busy || !canPreview}>
              {agent.connected ? c.agentSaveChanges : c.agentConnect}
            </button>
          </div>
        </div>
      </form>
    </Dialog>
  );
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
