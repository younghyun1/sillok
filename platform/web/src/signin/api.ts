import { request } from "../worker/http.ts";

type State = { state: string | null };
type Ticket = { ticket: string };
export type Action =
  | (State & { action: "open" })
  | { action: "enroll"; state: string; name: string }
  | (State & { action: "password"; name: string; password: string; otp: string })
  | (State & { action: "discover"; name: string | null })
  | { action: "recover"; name: string; password: string | null; first: string; second: string | null }
  | (Ticket & { action: "authenticate" | "register"; credential: RegistrationResponseJSON | AuthenticationResponseJSON })
  | (Ticket & { action: "set_password"; password: string })
  | (Ticket & { action: "verify_otp"; otp: string })
  | (Ticket & { action: "save_codes"; proof: string })
  | (Ticket & { action: "remove_passkey"; id: string })
  | (Ticket & { action: "rotate_codes" | "sign_out_all" | "disable_password" | "add_passkey" });

export type Target = "web" | "desktop" | "mobile" | null;
export type Start = { step: "start"; target: Target; enroll: boolean; passkeys: boolean };
export type Inventory = { password: boolean; keys: [string, string][] };
export type Methods = Ticket & { step: "methods"; mode: "enroll" | "settings" | "reset"; methods: Inventory | null };
export type Pair = Ticket & { step: "pair"; key: string; width: number; pixels: string };
export type Codes = Ticket & { step: "codes"; codes: string[] };
export type Reply = Start | Methods | Pair | Codes
  | (Ticket & { step: "create"; options: PublicKeyCredentialCreationOptionsJSON })
  | (Ticket & { step: "sign"; options: PublicKeyCredentialRequestOptionsJSON })
  | { step: "approved"; redirect: string }
  | { step: "web"; state: string; code: string }
  | { step: "changed" };

export const token = /^[A-Za-z0-9_-]{43}$/;
export const supported = typeof PublicKeyCredential !== "undefined"
  && typeof PublicKeyCredential.parseCreationOptionsFromJSON === "function"
  && typeof PublicKeyCredential.parseRequestOptionsFromJSON === "function"
  && typeof PublicKeyCredential.prototype.toJSON === "function";

/** No session cookie, redirect or storage. Reject unrecognized steps before changing the page. */
export async function post(action: Action, signal: AbortSignal): Promise<Reply> {
  const reply = JSON.parse(await request({
    method: "POST", path: "auth/step", body: JSON.stringify(action), limit: 65_536,
  }, signal)) as Reply;
  if ("ticket" in reply && !token.test(reply.ticket)) throw new Error("invalid_response");
  switch (reply.step) {
    case "start":
      if ([null, "web", "desktop", "mobile"].includes(reply.target) &&
          typeof reply.enroll === "boolean" && typeof reply.passkeys === "boolean") return reply;
      break;
    case "methods":
      if (["settings", "reset", "enroll"].includes(reply.mode) &&
          (reply.mode !== "settings" || (reply.methods && reply.methods.keys.length <= 8))) return reply;
      break;
    case "pair":
      if (Number.isInteger(reply.width) && reply.width >= 21 && reply.width <= 177 &&
          reply.pixels.length === reply.width ** 2 && /^[01]+$/.test(reply.pixels) &&
          /^[A-Z2-7]{52}$/.test(reply.key)) return reply;
      break;
    case "codes":
      if (reply.codes.length === 10 && reply.codes.every(code => /^[A-Z2-7]{26}$/.test(code))) return reply;
      break;
    case "create": case "sign": case "web": case "approved": case "changed": return reply;
  }
  throw new Error("invalid_response");
}

/** A completed WebAuthn ceremony still needs the one-use ticket from the initial response. */
export async function passkey(reply: Extract<Reply, { step: "sign" | "create" }>, signal: AbortSignal): Promise<Reply> {
  const create = reply.step === "create";
  const assertion = create
    ? await navigator.credentials.create({ signal, publicKey: PublicKeyCredential.parseCreationOptionsFromJSON(reply.options) })
    : await navigator.credentials.get({ signal, publicKey: PublicKeyCredential.parseRequestOptionsFromJSON(reply.options) });
  if (!(assertion instanceof PublicKeyCredential)) throw new Error("credential");
  return post({ action: create ? "register" : "authenticate", ticket: reply.ticket, credential: assertion.toJSON() }, signal);
}

/** Match the exact native callback templates. Never accept an arbitrary redirect from a response. */
export function callback(raw: string, state: string | null, target: Target): string {
  const url = new URL(raw);
  const code = url.searchParams.get("code");
  const base = target === "mobile" ? "sillok://account/callback"
    : target === "desktop" && Number(url.port) >= 1024 ? `http://127.0.0.1:${url.port}/callback` : "";
  if (!state || !code || !token.test(code) || !base || raw !== `${base}?state=${state}&code=${code}`)
    throw new Error("invalid_response");
  return raw;
}
