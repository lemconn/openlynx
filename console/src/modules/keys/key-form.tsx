import { useState, type FormEvent } from "react";
import type { Resource } from "@/shared/api";
import type { Copy } from "@/shared/i18n";

export function KeyForm({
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

  function submit(event: FormEvent) {
    event.preventDefault();
    onSave({ id });
  }

  return (
    <form onSubmit={submit} autoComplete="off" className="resource-form">
      <fieldset className="resource-fields" disabled={busy}>
        <label>
          {c.keyId}
          <input
            value={id}
            onChange={e => setId(e.target.value)}
            required
            spellCheck={false}
          />
        </label>
      </fieldset>
      {error && <p role="alert" className="form-error modal-form-error">{error}</p>}
      <footer className="modal-footer">
        <button type="button" className="button" disabled={busy} onClick={cancel}>{c.cancel}</button>
        <button type="submit" className="button primary" disabled={busy || !id.trim()}>{c.save}</button>
      </footer>
    </form>
  );
}
