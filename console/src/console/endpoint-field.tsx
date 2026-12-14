import { useId } from "react";
import type { ApiId } from "./api";
import type { Copy } from "./copy";
import { maskedEndpoint, protocols } from "./provider-endpoints";
import { Select } from "./select";

export function EndpointField({
  value,
  onChange,
  api,
  onApiChange,
  apis,
  onApisChange,
  multiApi = false,
  resolvedEndpoint,
  resolvedEndpoints,
  c,
  keptQuery = false,
}: {
  value: string;
  onChange: (value: string) => void;
  api: ApiId;
  onApiChange: (api: ApiId) => void;
  apis?: ApiId[];
  onApisChange?: (apis: ApiId[]) => void;
  multiApi?: boolean;
  resolvedEndpoint?: string;
  resolvedEndpoints?: string[];
  c: Copy;
  keptQuery?: boolean;
}) {
  const inputId = useId();
  const apiId = useId();
  const raw = value.trim();
  const activeApis = apis?.length ? apis : [api];
  const previews = multiApi
    ? (resolvedEndpoints ?? (resolvedEndpoint ? [resolvedEndpoint] : []))
    : (resolvedEndpoint ? [resolvedEndpoint] : []);

  function toggleApi(id: ApiId) {
    if (!onApisChange) return;
    if (activeApis.includes(id)) {
      if (activeApis.length === 1) return;
      onApisChange(activeApis.filter(item => item !== id));
    } else {
      onApisChange([...activeApis, id]);
    }
  }

  return (
    <div className="endpoint-stack">
      {multiApi ? (
        <>
          <div className="field-group">
            <label htmlFor={inputId}>{c.baseUrl}</label>
            <input
              id={inputId}
              type="text"
              inputMode="url"
              required
              value={value}
              spellCheck={false}
              placeholder="https://api.example.com/v1"
              aria-describedby={inputId + "-hint"}
              onChange={event => onChange(event.target.value)}
            />
          </div>
          <div className="field-group">
            <span id={apiId} className="field-label">{c.apiProtocol}</span>
            <div className="api-pills" role="group" aria-labelledby={apiId}>
              {protocols.map(p => (
                <button
                  key={p.id}
                  type="button"
                  className="api-pill"
                  aria-pressed={activeApis.includes(p.id)}
                  onClick={() => toggleApi(p.id)}
                >
                  {p.name}
                </button>
              ))}
            </div>
          </div>
        </>
      ) : (
        <div className="endpoint-row-fields">
          <div className="field-group">
            <label htmlFor={inputId}>{c.baseUrl}</label>
            <input
              id={inputId}
              type="text"
              inputMode="url"
              required
              value={value}
              spellCheck={false}
              placeholder="https://api.example.com/v1"
              aria-describedby={inputId + "-hint"}
              onChange={event => onChange(event.target.value)}
            />
          </div>
          <div className="field-group">
            <label htmlFor={apiId}>{c.apiProtocol}</label>
            <Select
              id={apiId}
              value={api}
              onChange={onApiChange}
              options={protocols.map(p => ({ value: p.id, label: p.name }))}
            />
          </div>
        </div>
      )}
      {previews.length > 0 ? (
        <output aria-label={c.effectiveEndpoint} className="endpoint-preview" id={inputId + "-hint"}>
          {previews.map(url => maskedEndpoint(url, keptQuery)).join("\n")}
        </output>
      ) : (
        <small id={inputId + "-hint"} className={raw ? "field-error" : undefined}>
          {c.baseUrlHint}
        </small>
      )}
    </div>
  );
}
