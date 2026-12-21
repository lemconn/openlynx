import { NavLink } from "react-router-dom";
import type { Copy } from "@/shared/i18n";

export function ModelSectionTabs({
  modelsCount,
  providersCount,
  c,
}: {
  modelsCount: number;
  providersCount: number;
  c: Copy;
}) {
  return (
    <nav className="resource-tabs" aria-label={c.modelViews}>
      <NavLink to="/models" end aria-label={c.models}>
        <span>{c.models}</span>
        <span className="tab-count num" aria-hidden="true">{modelsCount}</span>
      </NavLink>
      <NavLink to="/models/providers" aria-label={c.providers}>
        <span>{c.providers}</span>
        <span className="tab-count num" aria-hidden="true">{providersCount}</span>
      </NavLink>
    </nav>
  );
}
