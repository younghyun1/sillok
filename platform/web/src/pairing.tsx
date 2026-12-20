import { createEffect } from "solid-js";
import type { Address, Offer } from "./model.ts";
import { useWorkspace } from "./workspace.tsx";

export function recipient(value: string): { address: Address; fingerprint: string } | null {
  const parts = value.trim().split("/");
  const [, , account, device, fingerprint] = parts;
  const id = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
  if (parts.length !== 5 || parts[0] !== "sillok2" || parts[1] !== "device" || !account || !device ||
      !id.test(account) || !id.test(device) || !fingerprint || !/^[0-9a-f]{64}$/.test(fingerprint)) return null;
  return { address: { account, device }, fingerprint };
}

export const approval = (offer: Offer) =>
  ["sillok2", "grant", offer.scope.stream, offer.fingerprint, offer.pin].join("/");

export function Pairing(props: { value: string }) {
  const app = useWorkspace();
  let canvas: HTMLCanvasElement | undefined;
  createEffect(() => props.value, value => {
    let alive = true;
    void app.client.call("qr", value).then(matrix => {
      if (!alive || !canvas) return;
      const side = Math.sqrt(matrix.length);
      if (!Number.isInteger(side)) return;
      const size = (side + 8) * 4;
      canvas.width = size;
      canvas.height = size;
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      ctx.fillStyle = "white";
      ctx.fillRect(0, 0, size, size);
      ctx.fillStyle = "black";
      for (const [i, dark] of matrix.entries()) if (dark)
        ctx.fillRect(4 * (4 + i % side), 4 * (4 + Math.floor(i / side)), 4, 4);
    }).catch(app.fail);
    return () => { alive = false; };
  });
  return <div class="pairing">
    <canvas aria-label="Pairing QR code" ref={el => { canvas = el; }}/>
    <div class="stack">
      <code>{props.value}</code>
      <button class="outline" onClick={() => void navigator.clipboard.writeText(props.value)
        .then(() => app.say({ text: "Copied public code" })).catch(app.fail)}>Copy code</button>
    </div>
  </div>;
}
