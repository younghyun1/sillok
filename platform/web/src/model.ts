export type Ref = { archive: string; item: string };
export type Role = "owner" | "editor" | "participant" | "viewer";
export type Access = "current" | "full" | "new";
export type Scope = { archive: string; stream: string; epoch: number };
export type Kind = "private" | "shared" | "work" | "personal";
export type Archive = { scope: Scope; name: string; kind: Kind; role: Role; partial: boolean };
export type Group = { id: string; name: string; parent: string | null; icon: string; accent: number | null; position: number };
export type Status = "open" | "active" | "blocked" | "completed";
export type Predicate = "recurring" | { category: string } | { status: Status } | { tag: string } | { frequency: string }
  | { parent: string } | { archive: string } | { kind: "task" | "objective" } | { repository: string }
  | { due: { from: string; through: string } };
export type Filter = {
  id: string; name: string; position: number; compact: boolean; group: "none" | "archive" | "status" | "parent" | "day";
  all: Predicate[]; any: Predicate[]; exclude: Predicate[];
};
export type State = {
  profile: string; account: string; device: string; work: string; personal: string; generation: number;
  archives: Archive[];
  catalog: { groups: [string, string, Group][]; views: [string, string, Filter][] };
};
export const panes = ["today", "inbox", "upcoming", "all", "history", "journal", "insights", "trash", "search"] as const;
export type Pane = typeof panes[number];
export type Cursor = { lane: number; updated: number; key: Ref } | { at: number; operation: string; archive: string };
export type ParentCursor = { updated: number; item: string };
export type ParentLookup = {
  archive: string; chosen: string | null; exclude: string[]; text: string; completed: boolean;
  exact_task: boolean; after: ParentCursor | null; number?: number;
};
type ParentLabel = { id: string; title: string; completed: boolean };
export type Parents = { selected: ParentLabel | null; items: ParentLabel[]; next: ParentCursor | null; pagination?: Pagination };
export type Branch = { key: Ref; number: number };
export type Outline = { expanded: Branch[]; preview?: boolean };
export type OutlineNode = { depth: number; continuations: number; children: number; page?: Pagination };
export type Query = {
  outline?: Outline | null;
  area?: "summary" | "notes" | "history";
  pane: Pane; date: string; zone: string; archive: string | null; text: string; category: string | null;
  view: Ref | null; only?: Ref | null; parent: Ref | null; after: Cursor | null; limit: number; number?: number;
};
export type Outcome = { type: "done"; amount: number } | { type: "snooze"; until: string } | { type: "skip" | "undo" };
export type Occasion = {
  amount: number;
  key: { archive: string; series: string; revision: string; member: string | null; nominal: unknown };
  slot: { wall: string; when: string; paused: boolean; skipped: boolean; adjusted: boolean };
  outcome: Outcome | null; action: string | null; actor: string | null; actual: string | null; eligible: boolean;
};
export type Summary = {
  done: number; missed: number; skipped: number; paused: number; upcoming: number; late: number; latency_ms: number;
};
export type Card = {
  section?: string;
  parent_title?: string;
  node?: OutlineNode;
  key: Ref; version: string; title: string; icon: string; accent: number | null; due: string | null;
  objective: boolean; completed: boolean; status: Status; trashed: boolean; recurring: boolean; scheduled: boolean;
  amount: number; editable: boolean; next: Occasion | null; updated: number; alert: boolean; muted: boolean;
  parent: string | null; early: number; summary: Summary;
};
export type Activity = { operation: string; author: string; version: string; conflict: boolean };
export type Tick = { activity?: Activity; can_undo: boolean; finished?: string; key: Ref; when: string; planned: Occasion | null; label: string };
export type Relocate = { key: Ref; revision: string; zone: string; next_ms: number };
export type Pagination = { number: number; pages: number; total: number };
export type Page = {
  pagination?: Pagination;
  empty?: { title: string; detail: string; offer_creation: boolean };
  compact: boolean | null;
  refresh_ms: number | null;
  travel: { request: Relocate; title: string; previous: string; previous_ms: number | null } | null;
  generation: number; items: Card[]; next: Cursor | null; pending: number; conflicts: number;
  last_sync: number | null; destinations: number; timeline: Tick[]; condensed: boolean;
};
export type Item = {
  id: string; kind: "task" | "objective"; title: string; purpose: string | null; note: string | null; status: Status;
  parent: string | null; due: string | null; tags: string[]; categories: string[]; icon: string; accent: number | null;
};
export const presets = {
  Once: "Once", Daily: "Daily", Local: "Hourly", Weekly: "Weekly", Interval: "Elapsed interval",
  Monthly: "Monthly", LastWeekday: "Last weekday", Yearly: "Yearly", After: "After completion",
  DailyGoal: "Daily goal", WeeklyGoal: "Weekly goal",
} as const;
export type Preset = keyof typeof presets;
export type Field = "Start" | "Times" | "Through" | "Count" | "Zone" | "Step" | "WindowStart" | "WindowEnd"
  | "MonthDay" | "Month" | "WeekStart" | "Target" | "QuietFrom" | "QuietUntil" | "PauseFrom" | "PauseUntil"
  | "Unit" | "Scale" | "Amount" | "Assignee";
export type Schedule = {
  preset: Preset; fields: Partial<Record<Field, string>>; days: number; advanced: boolean; quiet: boolean;
  defer: boolean; strong: boolean; sensitive: boolean; enabled: boolean; follow: boolean; last: boolean;
  clear_pauses: boolean; changed: boolean; alerts_changed: boolean;
};
export type Creation = "Task" | "Log" | "Chore" | "Objective";
export type Open = { archive: string; item: string | null; creation: Creation; date: string; zone: string; time: string };
export type Editor = {
  key: Ref; creation: Creation; item: Item; schedule: Schedule; date: string; purpose: string; note: string;
  parent: string; tags: string; accent: string; reason: string; move_time: string; quantity: string;
  dirty: boolean; base: string | null;
};
export type Draft = { editor: Editor; schedule: string | null; reminder: string | null };
export type Detail = {
  explanation: string[];
  archive: string; version: string; item: Item; created: number; updated: number; revision: string | null;
  reason: string | null; repository: string | null; children: number; muted: boolean; alert_version: string | null;
};
export type Entry = { id: string; author: string; at: string; label: string; conflict: boolean };
export type Mark = "rest" | "paused" | "skipped" | "planned" | "open" | "gap" | "partial" | "done";
export type Chore = { key: Ref; title: string; marks: Mark[]; checked: number; gaps: number; returns: number; last_gap: string | null };
export type Report = {
  chores: { rows: Chore[]; more: boolean };
  refresh_ms: number | null;
  generation: number; next: Cursor | null; days: { date: string; counts: Summary; work: number }[];
  hours: Summary[]; amounts: { unit: string; scale: number; amount: number }[]; incomplete: boolean;
};
export type Patch = { type: "due" | "move"; value: string | null } | { type: "status"; value: Status }
  | { type: "attach" | "detach"; value: string };
export type Change = { type: "trash"; base: string; item: string; reason: string }
  | { type: "restore"; base: string; item: string; confirm_reminders: boolean }
  | { type: "group"; base: string | null; category: Group }
  | { type: "ungroup"; base: string; category: string }
  | { type: "filter"; base: string | null; view: Filter }
  | { type: "forget"; base: string; view: string };
export type Address = { account: string; device: string };
export type Peer = { issued?: number; address: Address; role: Role; fingerprint: string; since: number; after: number };
export type Destination = {
  scope: Scope; pin: string; service: { generation: string; position: number } | null; queued: number;
  isolated: number; acknowledged: number; devices: number; applied: number; last_ms: number | null; error: string | null;
};
export type Offer = {
  id: string; scope: Scope; issuer: Address; fingerprint: string; pin: string; role: Role; history: Access; expires_ms: number;
};
export type Connections = {
  origin: string | null; signed_in: boolean; online: boolean; quic: boolean; error: string | null;
  fingerprint: string; archives: Destination[]; invitations: Offer[]; empty: string[];
};
export type Inventory = {
  devices: { device: string; fingerprint: string; created_ms: number }[];
  holds: { stream: string; device: string }[];
};
export type Control = { action: "publish" | "rotate"; archive: string }
  | { action: "contact"; address: Address }
  | { action: "invite_account"; subject: string | null }
  | { action: "invite"; address: Address; archive: string; fingerprint: string; role: Role; history: Access }
  | { action: "accept"; stream: string; name: string; kind: Kind; issuer: string; pin: string }
  | { action: "access"; archive: string; epoch: number; account: string; role: Role; transfer: boolean }
  | { action: "remove"; archive: string; address: Address }
  | { action: "inventory" }
  | { action: "retire"; archive: string; epoch: number; devices: string[] }
  | { action: "revoke"; device: string }
  | { action: "push"; registration: null | { service: "browser"; token: string } }
  | { action: "sign_out" | "sync" | "catch_up" };
export type Result = { result: "inventory"; inventory: Inventory } | { result: "done" } | { result: "browser"; url: string }
  | { result: "contact"; address: Address; fingerprint: string } | { result: "enrollment"; token: string }
  | { result: "published"; scope: Scope; pin: string };
