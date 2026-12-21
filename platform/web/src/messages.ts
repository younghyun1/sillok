import type { Grant } from "./lifetime.ts";
import type { Card, Change, Connections, Control, Detail, Draft, Entry, Occasion, Open, Outcome,
  Page, Pagination, ParentLookup, Parents, Patch, Peer, Query, Ref, Relocate, Report, Result, State } from "./model.ts";

export const demo = import.meta.env.MODE === "demo";
export type Identify = { password: string; recovery: string; previous: string; file?: Blob; readonly: boolean; hours?: number };
export type Access = Identify | { resume: string };
export type Opened = { state: State; readonly: boolean; grant?: Grant; unavailable?: boolean };
export type StateOfStorage = { exists: boolean; durable: boolean };
export type Callback = { code: string; state: string; invite: string | null };
export type Saved = { key: Ref; modified: number; content: string };
export type Prompt = { handle: string; title: string | null; fire: number };
export type Target = { item: Card["key"]["item"]; base: string; id: string };

// The names and payloads mirror the Rust request enum and browser-specific form helpers.
export type Review = {
  sequence: number; archive: string; operation: string; name: string; at: string; mine: boolean;
  item: string | null; title: string | null; label: string; proposed: string;
};

export interface Local {
  conflicts: [{ archive: string | null; before: number | null }, Review[]];
  acknowledge: [{ archive: string; operation: string }, number];
  state: [undefined, State];
  connections: [undefined, Connections];
  members: [string, Peer[]];
  page: [Query, Page];
  parents: [ParentLookup, Parents];
  report: [{ query: Query; days: number }, Report];
  history_page: [{ key: Ref; number: number; limit: number }, { pagination: Pagination; rows: [number, Entry][] }];
  history: [{ key: Ref; before: number | null; limit: number }, [number, Entry][]];
  detail: [Ref, Detail];
  archive: [{ name: string; shared: boolean }, string];
  patch: [{ archive: string; targets: Target[]; action: Patch }, number];
  click: [{ handle: string; click: "done" | "skip" | "snooze" | "dismiss" }, number];
  snooze: [Occasion, { after: string; through: string; constrained: boolean }];
  act: [{ id: string; occasion: Occasion; outcome: Outcome; supersedes: string | null }, number];
  save: [{ archive: string; mutations: { id: string; change: Change }[] }, number];
  travel: [{ request: Relocate; apply: boolean }, number];
  mute: [{ key: Ref; muted: boolean }, number];
  resume: [Ref, Saved | null];
  draft: [{ key: Ref; content: string }, undefined];
  security: [undefined, { label: string; detail: string }[]];
  doctor: [undefined, undefined];
}

export interface Calls {
  alerts: [undefined, { wake: number | null; alerts: Prompt[] }];
  inspect: [undefined, StateOfStorage];
  kit: [undefined, string];
  unlock: [Access, Opened];
  backup: [undefined, Blob];
  erase: [string, undefined];
  qr: [string, Uint8Array];
  request: [{ [K in keyof Local]: { request: K; payload: Local[K][0] } }[keyof Local], unknown];
  open: [Open, Draft];
  compare: [Draft, { overlap: boolean; changes: string[]; proposal: Draft }];
  preview: [Draft, string[]];
  commit: [Draft, Ref];
  copy: [Draft, Ref];
  begin: [string | null, Result];
  exchange: [Callback, Result];
  control: [Control, Result];
  transport: [boolean, undefined];
  forget: [undefined, undefined];
  foreground: [boolean, undefined];
}

export type Call = { [K in keyof Calls]: { id: number; kind: K; body: Calls[K][0] } }[keyof Calls];
export type Download = [archive: string, applied: number, through: number];
export type Event =
  | { event: "reply"; id: number; value: unknown }
  | { event: "error"; id: number; code: string; fatal: boolean }
  | { event: "progress"; value: Download | null }
  | { event: "update" }
  | { event: "session"; status: string }
  | { event: "sealed"; code: string };
