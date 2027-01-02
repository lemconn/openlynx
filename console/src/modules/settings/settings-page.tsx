import { useEffect, useRef, useState, type FormEvent } from "react";
import { useLocation } from "react-router-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { KeysSection } from "@/modules/keys/keys-page";
import { clearPassword, ConsoleApiError, getSettings, savePassword, saveSettings } from "@/shared/api";
import { OpenLynxMark } from "@/ui/brand-logo";
import type { Copy } from "@/shared/i18n";
import { RefreshButton } from "@/ui/refresh-button";
import { QueryError } from "@/ui/query-error";
import { Select } from "@/ui/select";
import type { ThemeMode } from "@/shared/theme";
import { useToast } from "@/ui/toast-context";

interface PasswordProps {
  c: Copy;
  passwordSet: boolean;
  onPasswordChanged: (passwordSet: boolean) => void;
}

function PasswordForm({ c, passwordSet, onPasswordChanged }: PasswordProps) {
  const notify = useToast();
  const currentInput = useRef<HTMLInputElement>(null);
  const [removing, setRemoving] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<"passwordMismatch" | "incorrectCurrent" | "passwordTooLong" | "passwordUpdateFailed" | null>(null);

  function toggleRemoval() {
    currentInput.current?.form?.reset();
    currentInput.current?.focus();
    setError(null);
    setRemoving(value => !value);
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    const form = event.currentTarget;
    const fields = new FormData(form);
    const current = String(fields.get("current_password") ?? "");
    setBusy(true);
    setError(null);
    try {
      if (removing) {
        await clearPassword(current);
        notify(c.passwordRemoved);
      } else {
        const next = String(fields.get("new_password"));
        if (next !== fields.get("confirm_password")) {
          setError("passwordMismatch");
          return;
        }
        if (new TextEncoder().encode(next).byteLength > 1024) {
          setError("passwordTooLong");
          return;
        }
        await savePassword(next, passwordSet ? current : undefined);
      }
      form.reset();
      onPasswordChanged(!removing);
    } catch (cause) {
      setError(cause instanceof ConsoleApiError && cause.code === "invalid_current_password" ? "incorrectCurrent" : "passwordUpdateFailed");
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="card settings-card">
      <div className="card-head">
        <h2 id="password-heading">{c.consolePassword}</h2>
      </div>
      <div className="card-body">
        <p id="password-hint" className="settings-desc" style={{ marginBottom: 14 }}>
          {removing ? c.removePasswordHint : passwordSet ? c.changePasswordHint : c.setPasswordHint}
        </p>
        <form className="settings-body" aria-labelledby="password-heading" aria-describedby="password-hint" onSubmit={submit}>
          <fieldset className="resource-fields" disabled={busy} onChange={() => setError(null)}>
            {passwordSet && (
              <label>
                {c.currentPassword}
                <input
                  ref={currentInput}
                  name="current_password"
                  type="password"
                  autoComplete="current-password"
                  required
                  aria-invalid={error === "incorrectCurrent"}
                  aria-describedby={error === "incorrectCurrent" ? "password-error" : undefined}
                />
              </label>
            )}
            {!removing && (
              <>
                <label>
                  {c.newPassword}
                  <input
                    name="new_password"
                    type="password"
                    autoComplete="new-password"
                    required
                    aria-invalid={error === "passwordTooLong"}
                    aria-describedby={error === "passwordTooLong" ? "password-error" : undefined}
                  />
                </label>
                <label>
                  {c.confirmPassword}
                  <input
                    name="confirm_password"
                    type="password"
                    autoComplete="new-password"
                    required
                    aria-invalid={error === "passwordMismatch"}
                    aria-describedby={error === "passwordMismatch" ? "password-error" : undefined}
                  />
                </label>
              </>
            )}
            {error && <p id="password-error" className="form-error" role="alert">{c[error]}</p>}
            <div className="form-actions">
              <button type="submit" className={removing ? "button danger" : "button primary"}>
                {removing ? c.removePassword : passwordSet ? c.changePassword : c.setPassword}
              </button>
              {passwordSet && (
                <button type="button" className={removing ? "button" : "button danger"} onClick={toggleRemoval}>
                  {removing ? c.cancel : c.removePassword}
                </button>
              )}
            </div>
          </fieldset>
        </form>
      </div>
    </section>
  );
}

export function Settings({
  c,
  passwordSet,
  onPasswordChanged,
  themeMode,
  setThemeMode,
}: PasswordProps & {
  themeMode: ThemeMode;
  setThemeMode: (mode: ThemeMode) => void;
}) {
  const client = useQueryClient();
  const notify = useToast();
  const location = useLocation();
  const query = useQuery({ queryKey: ["console", "settings"], queryFn: ({ signal }) => getSettings(signal) });
  const [draft, setDraft] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState("");
  const days = draft ?? String(query.data?.log_retention_days ?? "");
  const numericDays = Math.min(90, Math.max(1, Number(days) || 1));
  const origin = import.meta.env.DEV ? import.meta.env.DEV_GATEWAY_ORIGIN : window.location.origin;

  useEffect(() => {
    if (location.hash === "#keys") {
      document.getElementById("keys")?.scrollIntoView({ behavior: "smooth", block: "start" });
    }
  }, [location.hash]);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setSaved(false);
    setError("");
    try {
      const result = await saveSettings(Number(days));
      client.setQueryData(["console", "settings"], result);
      void client.invalidateQueries({ queryKey: ["console", "activity"] });
      void client.invalidateQueries({ queryKey: ["console", "logs"] });
      setDraft(null);
      setSaved(true);
      notify(c.saved);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="page-wrap page-narrow">
      <header className="page-heading">
        <div>
          <h1>{c.settings}</h1>
          <p>{c.settingsSummary}</p>
        </div>
        <div className="actions">
          <RefreshButton c={c} />
        </div>
      </header>

      <div className="settings-stack">
        <KeysSection c={c} />

        <section className="card settings-card">
          <div className="card-head">
            <h2>{c.retentionTitle}</h2>
          </div>
          <div className="card-body">
            <p className="settings-desc" style={{ marginBottom: 14 }}>{c.retentionHint}</p>
            {query.isError ? (
              <QueryError error={query.error} retry={() => void query.refetch()} c={c} />
            ) : !query.data ? (
              <p className="loading" role="status">{c.loading}</p>
            ) : (
              <form className="settings-body" onSubmit={submit}>
                <fieldset className="resource-fields" disabled={busy}>
                  <div className="retention-row">
                    <label htmlFor="retention-days">{c.retentionDays}</label>
                    <div className="retention-inputs">
                      <input
                        type="range"
                        min={1}
                        max={90}
                        value={numericDays}
                        aria-hidden="true"
                        tabIndex={-1}
                        onChange={e => { setDraft(e.target.value); setSaved(false); setError(""); }}
                      />
                      <input
                        id="retention-days"
                        type="number"
                        required
                        min={1}
                        max={4294967295}
                        step={1}
                        value={days}
                        onChange={e => { setDraft(e.target.value); setSaved(false); setError(""); }}
                      />
                    </div>
                  </div>
                  <div className="form-actions">
                    <button className="button primary" type="submit" disabled={Number(days) === query.data.log_retention_days}>
                      {c.saveChanges}
                    </button>
                    {saved && <span role="status" className="toolbar-status">{c.saved}</span>}
                  </div>
                </fieldset>
                {error && <p role="alert" className="form-error">{error}</p>}
              </form>
            )}
          </div>
        </section>

        <PasswordForm c={c} passwordSet={passwordSet} onPasswordChanged={onPasswordChanged} />

        <section className="card settings-card">
          <div className="card-head">
            <h2>{c.appearance}</h2>
          </div>
          <div className="setting-row">
            <div>
              <div className="setting-label">{c.appearance}</div>
              <div className="setting-help">{c.appearanceHint}</div>
            </div>
            <div style={{ width: 168 }}>
              <Select
                id="theme-select"
                ariaLabel={c.appearance}
                value={themeMode}
                onChange={setThemeMode}
                options={[
                  { value: "system", label: c.themeSystem },
                  { value: "light", label: c.themeLight },
                  { value: "dark", label: c.themeDark },
                ]}
              />
            </div>
          </div>
        </section>

        <section className="card settings-card">
          <div className="card-head">
            <h2>{c.about}</h2>
          </div>
          <div className="setting-row">
            <div className="setting-label">OpenLynx</div>
            <span className="about-brand"><OpenLynxMark />Personal AI Gateway</span>
          </div>
          <div className="setting-row">
            <div className="setting-label">{c.endpoint}</div>
            <span className="mono">{origin.replace(/^https?:\/\//, "")}</span>
          </div>
          <div className="setting-row">
            <div className="setting-label">{c.storage}</div>
            <span className="tag">{c.sqliteLocal}</span>
          </div>
          <div className="setting-row">
            <div className="setting-label">GitHub</div>
            <a
              className="mono setting-link"
              href="https://github.com/lemconn/openlynx"
              target="_blank"
              rel="noreferrer"
            >
              lemconn/openlynx
            </a>
          </div>
        </section>
      </div>
    </section>
  );
}
