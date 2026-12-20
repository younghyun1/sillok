export type Command = { path: string; method: "POST" | "GET" | "DELETE"; body: string | null; limit: number };

/** Read bounded UTF-8 from the exact origin. Compressed/chunked responses obey the decoded limit. */
export async function request(command: Command): Promise<string> {
  const { path, body, limit, method } = command;
  const url = new URL("/v2/" + path, location.origin);
  if (!url.pathname.startsWith("/v2/") || url.origin !== location.origin || url.protocol !== "https:")
    throw new Error("origin_pinned");
  const response = await fetch(url, {
    method, body, mode: "same-origin", credentials: "same-origin", cache: "no-store",
    referrerPolicy: "no-referrer", redirect: "error", signal: AbortSignal.timeout(35_000),
    headers: body === null ? { "X-Sillok-Web": "2" } :
      { "X-Sillok-Web": "2", "Content-Type": "application/json" },
  });
  if (!response.ok || !response.body || !response.headers.get("content-type")?.startsWith("application/json")) {
    await response.body?.cancel();
    switch (response.status) {
      case 401: throw new Error("sign_in_required");
      case 403: throw new Error("access_denied");
      case 409: throw new Error("stale_stream");
      case 429: throw new Error("busy");
      default: throw new Error("service_unavailable");
    }
  }
  const reader = response.body.getReader();
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let length = 0;
  let data = "";
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) return data + decoder.decode();
      length += value.byteLength;
      if (length > limit) {
        await reader.cancel();
        throw new Error("limit_exceeded");
      }
      data += decoder.decode(value, { stream: true });
    }
  } finally {
    reader.releaseLock();
  }
}
