import type { QueryClient } from "@tanstack/react-query";
import { saveResource, type Resource } from "@/shared/api";

export async function optimisticCreateResource(
  client: QueryClient,
  targetKind: "providers" | "models",
  body: object,
): Promise<Resource> {
  const added = await saveResource(targetKind, undefined, body);
  const queryKey = ["console", "list", targetKind];
  await client.cancelQueries({ queryKey, exact: true });
  client.setQueryData<Resource[]>(queryKey, current => [
    ...(current ?? []).filter(r => r.id !== added.id),
    added,
  ]);
  return added;
}
