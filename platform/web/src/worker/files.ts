// A portable file contains the encrypted root and the exact encrypted blocks, in order.
export const signature = "sillok-browser-v1";
export const limit = 2048;
export type Root = { revision: string; [key: string]: unknown };
export type Delta = {
  base: string | null;
  root: Root;
  total: number;
  blocks: [number, unknown][];
};

export function parseRoot(raw: string): Root {
  if (raw.length > 768 * 1024) throw new Error("limit_exceeded");
  const root = JSON.parse(raw) as Root;
  if (!root || typeof root.revision !== "string" || root.revision.length !== 36)
    throw new Error("storage_integrity");
  return root;
}

/** Decode one record at a time. An invalid length is rejected before decryption. */
export async function* records(file: Blob): AsyncGenerator<string> {
  if (file.size > 48 * 1024 * 1024) throw new Error("limit_exceeded");
  const reader = file.stream().pipeThrough(new TextDecoderStream("utf-8", { fatal: true })).getReader();
  let partial = "";
  let count = 0;
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      const parts = (partial + value).split("\n");
      partial = parts.pop() ?? "";
      if (partial.length > 768 * 1024) throw new Error("limit_exceeded");
      for (const line of parts) {
        if (++count > limit + 2 || line.length > (count === 2 ? 768 : 24) * 1024)
          throw new Error("limit_exceeded");
        if (count === 1) {
          if (line !== signature) throw new Error("storage_integrity");
        } else yield line;
      }
    }
    if (partial || count < 3) throw new Error("storage_integrity");
  } finally {
    reader.releaseLock();
  }
}
