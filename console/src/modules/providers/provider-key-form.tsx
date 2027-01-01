import { useId, useState } from "react";
import { Eye, EyeOff } from "lucide-react";
import type { EndpointMode } from "@/shared/api";
import type { Copy } from "@/shared/i18n";

export function ProviderKeyForm({
  c,
  busy,
  endpointMode = "fixed",
  endpointPlaceholder,
  error,
  onSave,
  onCancel,
  cancelLabel,
}: {
  c: Copy;
  busy: boolean;
  endpointMode?: EndpointMode;
  endpointPlaceholder?: string;
  error?: string;
  onSave: (input: { api_key: string; api_base?: string }) => void;
  onCancel?: () => void;
  cancelLabel?: string;
}) {
  const [apiBase, setApiBase] = useState("");
  const [key, setKey] = useState("");
  const [visible, setVisible] = useState(false);
  const endpointId = useId();
  const inputId = useId();
  const needsEndpoint = endpointMode === "required";
  const showsEndpoint = endpointMode !== "fixed";
  const submitDisabled = !key.trim() || (needsEndpoint && !apiBase.trim());

  return (
    <form autoComplete="off" className={onCancel ? "connect-form" : "inline-key-form"} onSubmit={event => {
      event.preventDefault();
      if (busy || submitDisabled) return;
      const trimmedBase = apiBase.trim();
      onSave({
        api_key: key.trim(),
        ...(showsEndpoint && trimmedBase ? { api_base: trimmedBase } : {}),
      });
      setKey("");
    }}>
      <fieldset className="resource-fields" disabled={busy}>
        {showsEndpoint && (
          <div className="field-group field-endpoint">
            <label htmlFor={endpointId}>
              {needsEndpoint ? c.upstreamEndpoint : c.upstreamEndpointOptional}
            </label>
            <input
              id={endpointId}
              type="url"
              required={needsEndpoint}
              placeholder={endpointPlaceholder}
              spellCheck={false}
              data-initial-focus={onCancel && needsEndpoint ? "" : undefined}
              value={apiBase}
              onChange={event => setApiBase(event.target.value)}
            />
            <small>{needsEndpoint ? c.builtinEndpointHint : c.builtinEndpointOptionalHint}</small>
          </div>
        )}
        <div className="field-group">
          <label htmlFor={inputId}>{c.upstreamKey}</label>
          <div className="secret-control">
            <input
              id={inputId}
              type={visible ? "text" : "password"}
              required
              autoComplete="new-password"
              spellCheck={false}
              data-initial-focus={onCancel && !needsEndpoint ? "" : undefined}
              value={key}
              onChange={event => setKey(event.target.value)}
            />
            <button
              type="button"
              className="secret-toggle"
              aria-label={visible ? c.hideKey : c.showKey}
              title={visible ? c.hideKey : c.showKey}
              onClick={() => setVisible(v => !v)}
            >
              {visible ? <EyeOff size={15} aria-hidden="true" /> : <Eye size={15} aria-hidden="true" />}
            </button>
          </div>
        </div>
        {error && <p role="alert" className="form-error modal-form-error">{error}</p>}
        <div className="key-actions">
          {onCancel && <button type="button" className="button" onClick={onCancel}>{cancelLabel ?? c.cancel}</button>}
          <button type="submit" className="button primary" disabled={submitDisabled}>{c.saveKey}</button>
        </div>
      </fieldset>
    </form>
  );
}
