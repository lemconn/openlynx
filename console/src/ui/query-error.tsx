import type { Copy } from "@/shared/i18n";

export function QueryError({ error, retry, c }: { error: Error; retry: () => void; c: Copy }) {
  return (
    <div className="feedback" role="alert">
      <strong>{c.failed}</strong>
      <p>{error.message}</p>
      <button type="button" className="button" onClick={retry}>{c.retry}</button>
    </div>
  );
}
