import { useIsFetching, useQueryClient } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import type { Copy } from "@/shared/i18n";

export function RefreshButton({ c }: { c: Copy }) {
  const client = useQueryClient();
  const fetching = useIsFetching({ queryKey: ["console"] });
  return (
    <button
      className="button"
      type="button"
      disabled={fetching > 0}
      onClick={() => void client.invalidateQueries({ queryKey: ["console"] })}
    >
      <RefreshCw className={fetching > 0 ? "spin" : undefined} />
      {c.refresh}
    </button>
  );
}
