import { useId, useState, type FormEvent } from "react";
import { Eye, EyeOff, Plus, X } from "lucide-react";
import type { McpTransport, Resource } from "@/shared/api";
import { sameOrigin } from "@/shared/catalog";
import type { Copy } from "@/shared/i18n";
import { Select } from "@/ui/select";

export function McpForm({
  row,
  busy,
  error,
  c,
  onSave,
  cancel,
}: {
  row?: Resource;
  busy: boolean;
  error?: string;
  c: Copy;
  onSave: (body: object) => void;
  cancel: () => void;
}) {
  const [id, setId] = useState(row?.id ?? "");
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
  const [secret, setSecret] = useState("");
  const [secretVisible, setSecretVisible] = useState(false);
  const [removeToken, setRemoveToken] = useState(false);

  const keyInputId = useId();
  const keepCredential = Boolean(row?.has_api_key && sameOrigin(row.url, url));
  const clearToken = Boolean(keepCredential && removeToken);

  function submit(event: FormEvent) {
    event.preventDefault();
    const trimmedKey = secret.trim();
    const body: Record<string, unknown> = {
      id: id.trim(),
      transport: mcpTransport,
      allowed_tools: tools,
    };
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
      if (clearToken || (row?.has_api_key && !keepCredential && !trimmedKey)) {
        body.api_key = null;
      } else if (trimmedKey) {
        body.api_key = trimmedKey;
      }
    }
    onSave(body);
  }

  const submitDisabled = busy
    || !id.trim()
    || tools.some(t => !t.trim())
    || (mcpTransport === "http" ? !url.trim() : !command.trim() || envEntries.some(e => !e.key.trim()));

  return (
    <form onSubmit={submit} autoComplete="off" className="resource-form">
      <fieldset className="resource-fields" disabled={busy}>
        <label>
          {c.serverId}
          <input value={id} onChange={e => setId(e.target.value)} required spellCheck={false} />
        </label>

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

        {mcpTransport === "http" && (
          <div className="field-group">
            <label htmlFor={keyInputId}>{c.token}</label>
            <div className="secret-control">
              <input
                id={keyInputId}
                type={secretVisible ? "text" : "password"}
                autoComplete="new-password"
                disabled={clearToken}
                aria-describedby="key-hint"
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
              <small id="key-hint">{c.newDestinationToken}</small>
            ) : (
              <small id="key-hint">{c.optionalToken}</small>
            )}
          </div>
        )}

        {mcpTransport === "http" && keepCredential && (
          <label className="checkbox">
            <input type="checkbox" checked={removeToken} onChange={e => setRemoveToken(e.target.checked)} />
            {c.removeToken}
          </label>
        )}
      </fieldset>
      {error && <p role="alert" className="form-error modal-form-error">{error}</p>}
      <footer className="modal-footer">
        <button type="button" className="button" disabled={busy} onClick={cancel}>{c.cancel}</button>
        <button type="submit" className="button primary" disabled={submitDisabled}>{c.save}</button>
      </footer>
    </form>
  );
}
