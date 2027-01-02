import { getKeySecret } from "@/shared/api";

export async function copyClientKey(id: string, signal: AbortSignal) {
  const contents = getKeySecret(id, signal).then(key => new Blob([key], { type: "text/plain" }));
  try {
    const clipboard = navigator.clipboard;
    if (typeof clipboard?.write === "function" && typeof ClipboardItem !== "undefined") {
      await Promise.all([contents, clipboard.write([new ClipboardItem({ "text/plain": contents })])]);
    } else {
      const key = await (await contents).text();
      signal.throwIfAborted();
      await clipboard.writeText(key);
    }
  } catch {
    return (await contents).text();
  }
}
