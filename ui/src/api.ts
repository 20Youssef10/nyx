// Studio API client: same-origin REST via fetch. Auth: Bearer token
// from localStorage (`nyx_token`) when set; loopback implicit-owner
// serves need none. §8 error bodies surface as ApiError.

export class ApiError extends Error {
  readonly code: string;
  readonly status: number;
  readonly hint?: string;

  constructor(code: string, message: string, status: number, hint?: string) {
    super(message);
    this.name = "ApiError";
    this.code = code;
    this.status = status;
    this.hint = hint;
  }
}

const TOKEN_KEY = "nyx_token";

export function getToken(): string | null {
  try {
    return localStorage.getItem(TOKEN_KEY);
  } catch {
    return null;
  }
}

export function setToken(token: string): void {
  try {
    if (token) localStorage.setItem(TOKEN_KEY, token);
    else localStorage.removeItem(TOKEN_KEY);
  } catch {
    /* storage unavailable (private mode) — token simply won't persist */
  }
}

export function clearToken(): void {
  setToken("");
}

function authHeaders(): Record<string, string> {
  const token = getToken();
  return token ? { Authorization: `Bearer ${token}` } : {};
}

function toApiError(status: number, body: unknown): ApiError {
  const err =
    typeof body === "object" && body !== null && "error" in body
      ? (body as { error: Record<string, unknown> }).error
      : {};
  const code = typeof err.code === "string" ? err.code : "internal";
  const message =
    typeof err.message === "string" ? err.message : `HTTP ${status}`;
  const hint = typeof err.hint === "string" ? err.hint : undefined;
  return new ApiError(code, message, status, hint);
}

async function parseBody(resp: Response): Promise<unknown> {
  const text = await resp.text();
  if (!text.trim()) return {};
  try {
    return JSON.parse(text) as unknown;
  } catch {
    return text;
  }
}

export async function apiJson<T = unknown>(
  path: string,
  init: { method?: string; body?: unknown } = {},
): Promise<T> {
  const resp = await fetch(path, {
    method: init.method ?? "GET",
    headers: { ...authHeaders(), "Content-Type": "application/json" },
    body: init.body !== undefined ? JSON.stringify(init.body) : undefined,
  });
  const data = await parseBody(resp);
  if (!resp.ok) throw toApiError(resp.status, data);
  return data as T;
}

export async function apiText(path: string): Promise<string> {
  const resp = await fetch(path, { headers: authHeaders() });
  const text = await resp.text();
  if (!resp.ok) {
    let parsed: unknown;
    try {
      parsed = JSON.parse(text) as unknown;
    } catch {
      parsed = undefined;
    }
    throw toApiError(resp.status, parsed);
  }
  return text;
}

export async function apiBlob(path: string): Promise<Blob> {
  const resp = await fetch(path, { headers: authHeaders() });
  if (!resp.ok) {
    const text = await resp.text();
    let parsed: unknown;
    try {
      parsed = JSON.parse(text) as unknown;
    } catch {
      parsed = undefined;
    }
    throw toApiError(resp.status, parsed);
  }
  return resp.blob();
}

// ---- Wire types (loose mirrors of nyx-iface shapes) ----

export interface JobStats {
  pages: number;
  queued: number;
  errors: number;
  bytes: number;
}

export interface JobStatus {
  id: string;
  op: string;
  state: string;
  spec: unknown;
  created_at: string;
  stats: JobStats;
}

export interface JobPage {
  data: JobStatus[];
  next_cursor: string | null;
}

export interface Dataset {
  id: string;
  name: string;
  item_count: number;
  created_at: string;
  updated_at: string;
}

export interface DatasetItem {
  url: string;
  snapshot_id: string;
  payload?: unknown;
  seq: number;
}

export interface Schedule {
  id: string;
  op: string;
  spec: unknown;
  cron: string;
  dataset?: string;
  enabled: boolean;
  next_due?: string;
  created_at: string;
}

export interface Monitor {
  id: string;
  targets: string[];
  threshold?: number;
  webhook_id?: string;
  enabled?: boolean;
  created_at: string;
}

export interface DiffEvent {
  id: string;
  monitor_id: string;
  url: string;
  snapshot_before: string;
  snapshot_after: string;
  simhash_distance: number;
  created_at: string;
}

export interface WebhookRegistration {
  id: string;
  url: string;
  events: string[];
  enabled?: boolean;
  created_at: string;
}

export interface SessionInfo {
  id: string;
  browser_kind?: string;
  created_at?: string;
  state?: string;
  principal_id?: string;
  profile_id?: string;
  engine?: string;
  expires_at?: string;
  source_trust?: string;
}

export interface ViewTicketIssue {
  ticket: string;
  ws_url: string;
  expires_at: string;
}

export interface InputOwnerInfo {
  owner: string;
  principal_id?: string;
  since?: string;
}
