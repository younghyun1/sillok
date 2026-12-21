// A portable file contains the encrypted root and the exact encrypted blocks, in order.
export const signature = "sillok-browser-v1";
// The v1 file framing is unchanged. The root authenticates the manifest version and image length.
export const vaultMiB = 512;
export const limit = vaultMiB * 64;
export const rootBytes = 1536 * 1024;
export const packetBytes = 24 * 1024;
const fileBytes = signature.length + rootBytes + limit * (packetBytes + 1) + 2;
export type Root = { revision: string; [key: string]: unknown };
export type Delta = {
  base: string | null;
  root: Root;
  total: number;
  blocks: number[];
};

export function parseRoot(raw: string): Root {
  if (raw.length > rootBytes) throw new Error("limit_exceeded");
  const root = JSON.parse(raw) as Root;
  if (!root || typeof root.revision !== "string" || root.revision.length !== 36)
    throw new Error("storage_integrity");
  return root;
}

/** Decode one record at a time. An invalid length is rejected before decryption. */
export async function* records(file: Blob): AsyncGenerator<string> {
  if (file.size > fileBytes) throw new Error("limit_exceeded");
  const reader = file.stream().pipeThrough(new TextDecoderStream("utf-8", { fatal: true })).getReader();
  let partial = "";
  let count = 0;
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      const parts = (partial + value).split("\n");
      partial = parts.pop() ?? "";
      for (const line of parts) {
        if (++count > limit + 2 || line.length > (count === 2 ? rootBytes : packetBytes))
          throw new Error("limit_exceeded");
        if (count === 1) {
          if (line !== signature) throw new Error("storage_integrity");
        } else yield line;
      }
      if (partial.length > (count === 1 ? rootBytes : packetBytes)) throw new Error("limit_exceeded");
    }
    if (partial || count < 3) throw new Error("storage_integrity");
  } finally {
    reader.releaseLock();
  }
}
