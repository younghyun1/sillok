/** The timer begins with a password unlock. Reloading or using the vault never extends it. */
export type Grant = { id: string; issued: number; until: number };
export const hours = [24, 8, 1] as const;
export const hour = 60 * 60_000;

export function validId(value: unknown): value is string {
  return typeof value === "string" && /^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/.test(value);
}

export function active(grant: Grant, now = Date.now()): boolean {
  return validId(grant.id) && Number.isSafeInteger(grant.issued) && Number.isSafeInteger(grant.until) &&
    grant.issued > 0 && grant.issued <= now && now < grant.until &&
    hours.some(value => grant.until - grant.issued === value * hour);
}

/** A delayed timer or wall clock correction must not buy another session within this process. */
export class Lifetime {
  readonly grant: Grant;
  readonly #end: number;
  constructor(grant: Grant) {
    this.grant = grant;
    this.#end = performance.now() + Math.max(0, grant.until - Date.now());
  }
  remaining(): number {
    const now = Date.now();
    if (!active(this.grant, now)) return 0;
    return Math.max(0, Math.min(this.grant.until - now, this.#end - performance.now()));
  }
  check(): void {
    if (this.remaining() <= 0) throw new Error("unlock_expired");
  }
}
