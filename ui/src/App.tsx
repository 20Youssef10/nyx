import {
  Fragment,
  useCallback,
  useEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import {
  ApiError,
  apiBlob,
  apiJson,
  apiText,
  clearToken,
  getToken,
  setToken,
  type Dataset,
  type DatasetItem,
  type DiffEvent,
  type JobPage,
  type JobStatus,
  type Monitor,
  type Schedule,
  type WebhookRegistration,
} from "./api";
import logoUrl from "./assets/nyx-logo.png";

type Screen = "jobs" | "datasets" | "schedules" | "monitors";

type Theme = "dark" | "light";

const THEME_KEY = "nyx-theme";

function initialTheme(): Theme {
  // The inline script in index.html has normally already applied the
  // theme before first paint; read it back so React state agrees.
  const applied = document.documentElement.dataset.theme;
  if (applied === "dark" || applied === "light") return applied;
  try {
    const stored = localStorage.getItem(THEME_KEY);
    if (stored === "dark" || stored === "light") return stored;
  } catch {
    /* storage unavailable — fall through to colour-scheme */
  }
  if (window.matchMedia("(prefers-color-scheme: light)").matches) {
    return "light";
  }
  return "dark";
}

function applyTheme(theme: Theme, animate: boolean): void {
  const root = document.documentElement;
  if (animate) {
    root.classList.add("theme-transition");
    window.setTimeout(() => root.classList.remove("theme-transition"), 200);
  }
  root.dataset.theme = theme;
  try {
    localStorage.setItem(THEME_KEY, theme);
  } catch {
    /* storage unavailable (private mode) — theme simply won't persist */
  }
}

function errorText(e: unknown): string {
  if (e instanceof ApiError) {
    return `${e.code} (${e.status}): ${e.message}${e.hint ? ` — ${e.hint}` : ""}`;
  }
  return e instanceof Error ? e.message : String(e);
}

function ErrorBanner({ error }: { error: unknown }) {
  if (!error) return null;
  return (
    <p role="alert" className="error-banner">
      {errorText(error)}
    </p>
  );
}

// Status is dot + text label, never colour alone.
function StatusPill({ state }: { state: string }) {
  const kind =
    state === "completed"
      ? "pill-success"
      : state === "failed" || state === "canceled"
        ? "pill-danger"
        : state === "running"
          ? "pill-info"
          : state === "queued" || state === "pending"
            ? "pill-warning"
            : "";
  return (
    <span className={`pill ${kind}`}>
      <span className="pill-dot" aria-hidden="true" />
      {state}
    </span>
  );
}

function SkeletonRows({ label }: { label: string }) {
  return (
    <div className="skeleton-wrap" aria-busy="true">
      <span className="sr-only">Loading {label}…</span>
      <span className="skeleton" aria-hidden="true" />
      <span className="skeleton" aria-hidden="true" />
      <span className="skeleton" aria-hidden="true" />
    </div>
  );
}

// Selectable table rows stay mouse-first (existing flow) but are also
// keyboard operable: Enter/Space activates the row.
function rowKeyHandler(
  activate: () => void,
): (e: ReactKeyboardEvent<HTMLTableRowElement>) => void {
  return (e) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      activate();
    }
  };
}

// ------------------------------------------------------------------ Jobs

function JobsScreen({ onNavigate }: { onNavigate: (s: Screen) => void }) {
  const [jobs, setJobs] = useState<JobStatus[]>([]);
  const [loading, setLoading] = useState(true);
  const [selected, setSelected] = useState<JobStatus | null>(null);
  const [events, setEvents] = useState<string[]>([]);
  const [polling, setPolling] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const sourceRef = useRef<EventSource | null>(null);

  const load = useCallback(async () => {
    try {
      const page = await apiJson<JobPage>("/v1/jobs?limit=50");
      setJobs(page.data);
      setError(null);
    } catch (e) {
      setError(e);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    if (!selected) return;
    const jobId = selected.id;
    setEvents([]);
    setPolling(false);
    let cancelled = false;

    // EventSource cannot send Authorization headers; in token mode it
    // will 401 and we fall back to authenticated polling below. In
    // loopback implicit-owner mode it streams directly.
    const es = new EventSource(`/v1/jobs/${encodeURIComponent(jobId)}/events`);
    sourceRef.current = es;
    es.onmessage = (ev) => {
      if (!cancelled) setEvents((prev) => [...prev.slice(-199), String(ev.data)]);
    };
    es.onerror = () => {
      if (cancelled) return;
      es.close();
      setPolling(true);
    };

    const poll = async () => {
      try {
        const status = await apiJson<JobStatus>(
          `/v1/jobs/${encodeURIComponent(jobId)}`,
        );
        if (!cancelled) setSelected(status);
      } catch {
        /* keep last known status */
      }
    };
    const timer = setInterval(() => {
      if (!cancelled) void poll();
    }, 2000);

    return () => {
      cancelled = true;
      es.close();
      clearInterval(timer);
    };
  }, [selected?.id]); // eslint-disable-line react-hooks/exhaustive-deps

  const cancel = async () => {
    if (!selected) return;
    try {
      const status = await apiJson<JobStatus>(
        `/v1/jobs/${encodeURIComponent(selected.id)}/cancel`,
        { method: "POST", body: {} },
      );
      setSelected(status);
      await load();
    } catch (e) {
      setError(e);
    }
  };

  return (
    <section aria-labelledby="jobs-heading">
      <h2 id="jobs-heading" className="sr-only">
        Jobs
      </h2>
      <ErrorBanner error={error} />
      {loading ? (
        <SkeletonRows label="jobs" />
      ) : jobs.length === 0 ? (
        <div className="empty-state">
          <h3>No jobs yet</h3>
          <p>
            Crawls you run or schedule appear here with their progress and
            results. Plan a scheduled crawl to collect your first pages —
            no terminal needed.
          </p>
          <button
            type="button"
            className="btn btn-primary"
            onClick={() => onNavigate("schedules")}
          >
            Plan a scheduled crawl
          </button>
        </div>
      ) : (
        <div className="table-wrap">
          <table>
            <thead>
              <tr>
                <th scope="col">ID</th>
                <th scope="col">Operation</th>
                <th scope="col">State</th>
                <th scope="col" className="num">
                  Pages
                </th>
                <th scope="col">Created</th>
              </tr>
            </thead>
            <tbody>
              {jobs.map((job) => (
                <tr
                  key={job.id}
                  data-testid="job-row"
                  data-id={job.id}
                  className={`row-selectable${selected?.id === job.id ? " selected" : ""}`}
                  aria-selected={selected?.id === job.id}
                  tabIndex={0}
                  onClick={() => setSelected(job)}
                  onKeyDown={rowKeyHandler(() => setSelected(job))}
                >
                  <td className="mono">{job.id}</td>
                  <td>{job.op}</td>
                  <td>
                    <StatusPill state={job.state} />
                  </td>
                  <td className="num">{job.stats?.pages ?? 0}</td>
                  <td className="muted">{job.created_at}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {selected && (
        <div className="panel" aria-label="Job detail">
          <div className="panel-head">
            <h3>
              <span className="mono">{selected.id}</span>
              <StatusPill state={selected.state} />
              {polling && <span className="muted">(polling)</span>}
            </h3>
            <button
              type="button"
              className="btn btn-danger"
              data-testid="job-cancel"
              onClick={() => void cancel()}
            >
              Cancel job
            </button>
          </div>
          <p className="muted">
            {selected.op} ·{" "}
            <span className="num">{selected.stats?.pages ?? 0}</span> pages ·{" "}
            <span className="num">{selected.stats?.errors ?? 0}</span> errors ·{" "}
            <span className="num">{selected.stats?.bytes ?? 0}</span> bytes
          </p>
          <details className="advanced">
            <summary>Advanced details</summary>
            <h4>Spec</h4>
            <pre>{JSON.stringify(selected.spec, null, 2)}</pre>
            <h4>Events</h4>
            <pre data-testid="job-events" className="events-box">
              {events.length ? events.join("\n") : "(no events yet)"}
            </pre>
          </details>
        </div>
      )}
    </section>
  );
}

// ------------------------------------------------------------------ Datasets

function DatasetsScreen({ onNavigate }: { onNavigate: (s: Screen) => void }) {
  const [datasets, setDatasets] = useState<Dataset[]>([]);
  const [loading, setLoading] = useState(true);
  const [selected, setSelected] = useState<Dataset | null>(null);
  const [items, setItems] = useState<DatasetItem[]>([]);
  const [itemsLoading, setItemsLoading] = useState(false);
  const [format, setFormat] = useState("csv");
  const [exportJob, setExportJob] = useState<string | null>(null);
  const [exporting, setExporting] = useState(false);
  const [error, setError] = useState<unknown>(null);

  const load = useCallback(async () => {
    try {
      setDatasets(await apiJson<Dataset[]>("/v1/datasets"));
      setError(null);
    } catch (e) {
      setError(e);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const open = async (ds: Dataset) => {
    setSelected(ds);
    setItems([]);
    setItemsLoading(true);
    try {
      const text = await apiText(
        `/v1/datasets/${encodeURIComponent(ds.id)}/items?limit=100`,
      );
      setItems(
        text
          .split("\n")
          .filter((l) => l.trim())
          .map((l) => JSON.parse(l) as DatasetItem),
      );
    } catch (e) {
      setError(e);
    } finally {
      setItemsLoading(false);
    }
  };

  const doExport = async () => {
    if (!selected) return;
    setExporting(true);
    try {
      const started = await apiJson<{ job: { id: string } }>(
        `/v1/datasets/${encodeURIComponent(selected.id)}/export`,
        { method: "POST", body: { format } },
      );
      const jobId = started.job.id;
      setExportJob(jobId);
      // Poll to completion, then download the artefact blob.
      const deadline = Date.now() + 180000;
      for (;;) {
        const status = await apiJson<JobStatus>(
          `/v1/jobs/${encodeURIComponent(jobId)}`,
        );
        if (status.state === "completed") break;
        if (status.state === "failed" || status.state === "canceled") {
          throw new Error(`export job ${status.state}`);
        }
        if (Date.now() > deadline) throw new Error("export timed out after 180s");
        await new Promise((r) => setTimeout(r, 1000));
      }
      const blob = await apiBlob(`/v1/jobs/${encodeURIComponent(jobId)}/artifact`);
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `${selected.name}.${format}`;
      document.body.appendChild(a);
      a.click();
      a.remove();
      URL.revokeObjectURL(url);
    } catch (e) {
      setError(e);
    } finally {
      setExporting(false);
    }
  };

  return (
    <section aria-labelledby="datasets-heading">
      <h2 id="datasets-heading" className="sr-only">
        Datasets
      </h2>
      <ErrorBanner error={error} />
      {loading ? (
        <SkeletonRows label="datasets" />
      ) : datasets.length === 0 ? (
        <div className="empty-state">
          <h3>No datasets yet</h3>
          <p>
            Pages collected by your crawls are stored in datasets you can
            browse and export as CSV. Run a crawl first — scheduling one
            takes a minute and needs no terminal.
          </p>
          <button
            type="button"
            className="btn btn-primary"
            onClick={() => onNavigate("schedules")}
          >
            Plan a scheduled crawl
          </button>
        </div>
      ) : (
        <div className="table-wrap">
          <table>
            <thead>
              <tr>
                <th scope="col">Name</th>
                <th scope="col" className="num">
                  Items
                </th>
                <th scope="col">Created</th>
              </tr>
            </thead>
            <tbody>
              {datasets.map((ds) => (
                <tr
                  key={ds.id}
                  data-testid="dataset-row"
                  data-id={ds.id}
                  className={`row-selectable${selected?.id === ds.id ? " selected" : ""}`}
                  aria-selected={selected?.id === ds.id}
                  tabIndex={0}
                  onClick={() => void open(ds)}
                  onKeyDown={rowKeyHandler(() => void open(ds))}
                >
                  <td>{ds.name}</td>
                  <td className="num">
                    <span className="badge">{ds.item_count}</span>
                  </td>
                  <td className="muted">{ds.created_at}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {selected && (
        <div className="panel" aria-label="Dataset detail">
          <div className="panel-head">
            <h3>{selected.name}</h3>
            <div className="inline-controls">
              <label htmlFor="export-format">Export format</label>
              <select
                id="export-format"
                data-testid="dataset-export-format"
                value={format}
                onChange={(e) => setFormat(e.target.value)}
              >
                <option value="jsonl">jsonl</option>
                <option value="csv">csv</option>
                <option value="parquet">parquet</option>
              </select>
              <button
                type="button"
                className="btn btn-primary"
                data-testid="dataset-export-btn"
                disabled={exporting}
                onClick={() => void doExport()}
              >
                {exporting ? "Exporting…" : "Export"}
              </button>
              {exportJob && (
                <span className="muted">export job: {exportJob}</span>
              )}
            </div>
          </div>
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th scope="col" className="num">
                    Seq
                  </th>
                  <th scope="col">URL</th>
                  <th scope="col">Snapshot</th>
                  <th scope="col">Payload</th>
                </tr>
              </thead>
              <tbody>
                {items.map((item) => (
                  <tr key={`${item.seq}-${item.url}`}>
                    <td className="num">{item.seq}</td>
                    <td className="mono">{item.url}</td>
                    <td className="mono">{item.snapshot_id}</td>
                    <td>
                      <details className="payload">
                        <summary>Advanced payload</summary>
                        <pre>{JSON.stringify(item.payload ?? null, null, 2)}</pre>
                      </details>
                    </td>
                  </tr>
                ))}
                {itemsLoading && (
                  <tr>
                    <td colSpan={4} className="muted">
                      Loading items…
                    </td>
                  </tr>
                )}
                {!itemsLoading && items.length === 0 && (
                  <tr>
                    <td colSpan={4} className="muted">
                      No items collected in this dataset yet.
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </section>
  );
}

// ------------------------------------------------------------------ Schedules

const SCHEDULE_OPS = ["crawl", "scrape.batch", "extract.batch", "dataset.reprocess"];
const CRON_PRESETS: Array<[string, string]> = [
  ["Every minute", "* * * * *"],
  ["Hourly", "0 * * * *"],
  ["Daily", "0 0 * * *"],
];

function SchedulesScreen() {
  const [schedules, setSchedules] = useState<Schedule[]>([]);
  const [loading, setLoading] = useState(true);
  const [op, setOp] = useState("crawl");
  const [cron, setCron] = useState("*/5 * * * *");
  const [dataset, setDataset] = useState("");
  const [specText, setSpecText] = useState('{"seeds":["https://example.com/"]}');
  const [formError, setFormError] = useState<string | null>(null);
  const [error, setError] = useState<unknown>(null);

  const load = useCallback(async () => {
    try {
      setSchedules(await apiJson<Schedule[]>("/v1/schedules"));
      setError(null);
    } catch (e) {
      setError(e);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const create = async () => {
    setFormError(null);
    let spec: unknown;
    try {
      spec = JSON.parse(specText) as unknown;
    } catch (e) {
      setFormError(`Spec is not valid JSON: ${e instanceof Error ? e.message : String(e)}`);
      return;
    }
    try {
      await apiJson("/v1/schedules", {
        method: "POST",
        body: {
          op,
          cron,
          spec,
          ...(dataset.trim() ? { dataset: dataset.trim() } : {}),
        },
      });
      await load();
    } catch (e) {
      setError(e);
    }
  };

  const remove = async (id: string) => {
    try {
      await apiJson(`/v1/schedules/${encodeURIComponent(id)}`, { method: "DELETE" });
      await load();
    } catch (e) {
      setError(e);
    }
  };

  return (
    <section aria-labelledby="schedules-heading">
      <h2 id="schedules-heading" className="sr-only">
        Schedules
      </h2>
      <ErrorBanner error={error} />
      <form
        className="panel"
        onSubmit={(e) => {
          e.preventDefault();
          void create();
        }}
      >
        <div className="panel-head">
          <h3>New schedule</h3>
        </div>
        <div className="field">
          <label htmlFor="schedule-op">Operation</label>
          <select
            id="schedule-op"
            data-testid="schedule-op"
            value={op}
            onChange={(e) => setOp(e.target.value)}
          >
            {SCHEDULE_OPS.map((o) => (
              <option key={o} value={o}>
                {o}
              </option>
            ))}
          </select>
          <span className="field-hint">
            What should run on the timetable below.
          </span>
        </div>
        <div className="field">
          <label htmlFor="schedule-cron">Schedule (cron)</label>
          <input
            id="schedule-cron"
            data-testid="schedule-cron"
            value={cron}
            onChange={(e) => setCron(e.target.value)}
          />
          <span className="field-hint">
            Five fields: minute hour day-of-month month day-of-week — or
            pick a preset.
          </span>
          <div className="preset-row">
            {CRON_PRESETS.map(([label, expr]) => (
              <button
                key={expr}
                type="button"
                className="btn btn-quiet btn-small"
                aria-pressed={cron === expr}
                onClick={() => setCron(expr)}
              >
                {label}
              </button>
            ))}
          </div>
        </div>
        <div className="field">
          <label htmlFor="schedule-dataset">Dataset (optional)</label>
          <input
            id="schedule-dataset"
            data-testid="schedule-dataset"
            value={dataset}
            onChange={(e) => setDataset(e.target.value)}
          />
          <span className="field-hint">
            Name for the results dataset. Leave blank if you do not need a
            named dataset.
          </span>
        </div>
        <details className="advanced">
          <summary data-testid="schedule-spec-toggle">
            Advanced: crawl spec (JSON)
          </summary>
          <div className="field">
            <label htmlFor="schedule-spec">Spec JSON</label>
            <textarea
              id="schedule-spec"
              className="mono-input"
              data-testid="schedule-spec"
              rows={4}
              value={specText}
              aria-invalid={formError ? true : undefined}
              aria-describedby={formError ? "schedule-spec-error" : "schedule-spec-hint"}
              onChange={(e) => setSpecText(e.target.value)}
            />
            <span className="field-hint" id="schedule-spec-hint">
              Starting addresses for a crawl look like{" "}
              {"{"}"seeds": ["https://example.com/"]{"}"}. The example
              above is ready to run as-is.
            </span>
          </div>
          {formError && (
            <p role="alert" className="error-banner" id="schedule-spec-error">
              {formError}
            </p>
          )}
        </details>
        <button
          type="submit"
          className="btn btn-primary"
          data-testid="schedule-create"
          style={{ marginTop: 14 }}
        >
          Create schedule
        </button>
      </form>

      {loading ? (
        <SkeletonRows label="schedules" />
      ) : schedules.length === 0 ? (
        <div className="empty-state">
          <h3>No schedules yet</h3>
          <p>
            Schedules run crawls automatically on a timetable — no terminal
            needed. Use the form above to plan your first one; it will
            appear in this list.
          </p>
        </div>
      ) : (
        <div className="table-wrap">
          <table>
            <thead>
              <tr>
                <th scope="col">ID</th>
                <th scope="col">Operation</th>
                <th scope="col">Schedule</th>
                <th scope="col">Dataset</th>
                <th scope="col">Next due</th>
                <th scope="col">Actions</th>
              </tr>
            </thead>
            <tbody>
              {schedules.map((s) => (
                <tr key={s.id} data-testid="schedule-row" data-id={s.id}>
                  <td className="mono">{s.id}</td>
                  <td>{s.op}</td>
                  <td className="mono">{s.cron}</td>
                  <td>{s.dataset ?? ""}</td>
                  <td className="muted">{s.next_due ?? ""}</td>
                  <td>
                    <button
                      type="button"
                      className="btn btn-danger btn-small"
                      aria-label={`Delete schedule ${s.id}`}
                      onClick={() => void remove(s.id)}
                    >
                      Delete
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}

// ------------------------------------------------------------------ Monitors

function MonitorsScreen() {
  const [monitors, setMonitors] = useState<Monitor[]>([]);
  const [loading, setLoading] = useState(true);
  const [webhooks, setWebhooks] = useState<WebhookRegistration[]>([]);
  const [targetsText, setTargetsText] = useState("");
  const [threshold, setThreshold] = useState(3);
  const [webhookId, setWebhookId] = useState("");
  const [expanded, setExpanded] = useState<Record<string, DiffEvent[] | null>>({});
  const [error, setError] = useState<unknown>(null);

  const load = useCallback(async () => {
    try {
      const [mons, hooks] = await Promise.all([
        apiJson<Monitor[]>("/v1/monitors"),
        apiJson<WebhookRegistration[]>("/v1/webhooks").catch(() => [] as WebhookRegistration[]),
      ]);
      setMonitors(mons);
      setWebhooks(hooks);
      setError(null);
    } catch (e) {
      setError(e);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const create = async () => {
    const targets = targetsText
      .split("\n")
      .map((t) => t.trim())
      .filter(Boolean);
    if (targets.length === 0) {
      setError(new Error("Add at least one target URL"));
      return;
    }
    try {
      await apiJson("/v1/monitors", {
        method: "POST",
        body: {
          targets,
          threshold,
          ...(webhookId ? { webhook_id: webhookId } : {}),
        },
      });
      await load();
    } catch (e) {
      setError(e);
    }
  };

  const toggleDiffs = async (monitorId: string) => {
    if (expanded[monitorId] !== undefined && expanded[monitorId] !== null) {
      setExpanded((prev) => ({ ...prev, [monitorId]: null }));
      return;
    }
    try {
      const page = await apiJson<{ data: DiffEvent[] }>(
        `/v1/monitors/${encodeURIComponent(monitorId)}/diffs?limit=50`,
      );
      setExpanded((prev) => ({ ...prev, [monitorId]: page.data }));
    } catch (e) {
      setError(e);
    }
  };

  return (
    <section aria-labelledby="monitors-heading">
      <h2 id="monitors-heading" className="sr-only">
        Monitors
      </h2>
      <ErrorBanner error={error} />
      <form
        className="panel"
        onSubmit={(e) => {
          e.preventDefault();
          void create();
        }}
      >
        <div className="panel-head">
          <h3>Watch pages for changes</h3>
        </div>
        <div className="field">
          <label htmlFor="monitor-targets">Pages to watch (one URL per line)</label>
          <textarea
            id="monitor-targets"
            className="mono-input"
            data-testid="monitor-targets"
            rows={3}
            placeholder="https://example.com/"
            value={targetsText}
            onChange={(e) => setTargetsText(e.target.value)}
          />
        </div>
        <div className="field">
          <label htmlFor="monitor-threshold">Change threshold</label>
          <input
            id="monitor-threshold"
            data-testid="monitor-threshold"
            type="number"
            min={0}
            value={threshold}
            onChange={(e) => setThreshold(Number(e.target.value))}
          />{" "}
          <span className="field-hint">
            How much a page must change before it counts as different.
          </span>
        </div>
        <div className="field">
          <label htmlFor="monitor-webhook">Webhook (optional)</label>
          <select
            id="monitor-webhook"
            data-testid="monitor-webhook"
            value={webhookId}
            onChange={(e) => setWebhookId(e.target.value)}
          >
            <option value="">none</option>
            {webhooks.map((w) => (
              <option key={w.id} value={w.id}>
                {w.url}
              </option>
            ))}
          </select>
          <span className="field-hint">
            Notify this webhook when a watched page changes.
          </span>
        </div>
        <button
          type="submit"
          className="btn btn-primary"
          data-testid="monitor-create"
        >
          Create monitor
        </button>
      </form>

      {loading ? (
        <SkeletonRows label="monitors" />
      ) : monitors.length === 0 ? (
        <div className="empty-state">
          <h3>No monitors yet</h3>
          <p>
            Monitors notice when watched pages change and record how far
            each page moved. Add your first page above and changes will be
            listed here.
          </p>
        </div>
      ) : (
        <div className="table-wrap">
          <table>
            <thead>
              <tr>
                <th scope="col">ID</th>
                <th scope="col">Pages watched</th>
                <th scope="col" className="num">
                  Threshold
                </th>
                <th scope="col">Diffs</th>
              </tr>
            </thead>
            <tbody>
              {monitors.map((m) => (
                <Fragment key={m.id}>
                  <tr data-testid="monitor-row" data-id={m.id}>
                    <td className="mono">{m.id}</td>
                    <td className="mono">{m.targets.join(", ")}</td>
                    <td className="num">{m.threshold ?? ""}</td>
                    <td>
                      <button
                        type="button"
                        className="btn btn-small"
                        aria-expanded={Boolean(expanded[m.id])}
                        onClick={() => void toggleDiffs(m.id)}
                      >
                        {expanded[m.id] ? "Hide diffs" : "Show diffs"}
                      </button>
                    </td>
                  </tr>
                  {expanded[m.id] && (
                    <tr>
                      <td colSpan={4}>
                        {(expanded[m.id] as DiffEvent[]).length === 0 ? (
                          <span className="muted">No changes recorded yet.</span>
                        ) : (
                          <ul>
                            {(expanded[m.id] as DiffEvent[]).map((d) => (
                              <li key={d.id}>
                                <span className="mono">{d.url}</span> — distance{" "}
                                <span className="num">{d.simhash_distance}</span>{" "}
                                <span className="muted">({d.created_at})</span>
                              </li>
                            ))}
                          </ul>
                        )}
                      </td>
                    </tr>
                  )}
                </Fragment>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}

// ------------------------------------------------------------------ App shell

const SCREEN_TITLES: Record<Screen, string> = {
  jobs: "Jobs",
  datasets: "Datasets",
  schedules: "Schedules",
  monitors: "Monitors",
};

export default function App() {
  const [screen, setScreen] = useState<Screen>("jobs");
  const [theme, setTheme] = useState<Theme>(() => initialTheme());
  const [tokenDraft, setTokenDraft] = useState(getToken() ?? "");
  const [healthy, setHealthy] = useState<boolean | null>(null);

  useEffect(() => {
    let cancelled = false;
    const poll = async () => {
      try {
        const resp = await fetch("/healthz");
        if (!cancelled) setHealthy(resp.ok);
      } catch {
        if (!cancelled) setHealthy(false);
      }
    };
    void poll();
    const timer = setInterval(() => void poll(), 10000);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, []);

  const toggleTheme = () => {
    const next: Theme = theme === "dark" ? "light" : "dark";
    setTheme(next);
    applyTheme(next, true);
  };

  const saveToken = () => {
    setToken(tokenDraft.trim());
  };
  const clearSavedToken = () => {
    clearToken();
    setTokenDraft("");
  };

  const navButton = (target: Screen, label: string) => (
    <button
      type="button"
      className={`nav-button${screen === target ? " nav-active" : ""}`}
      data-testid={`nav-${target}`}
      aria-current={screen === target ? "page" : undefined}
      onClick={() => setScreen(target)}
    >
      {label}
    </button>
  );

  const healthLabel =
    healthy === null ? "Checking…" : healthy ? "Connected" : "Offline";

  return (
    <div className="app">
      <aside className="sidebar">
        <div className="wordmark">
          <img
            className="wordmark-logo"
            src={logoUrl}
            alt=""
            width={28}
            height={28}
          />
          <span className="wordmark-text">
            <span className="wordmark-name">Nyx</span>
            <span className="wordmark-sub">The night crawler</span>
          </span>
        </div>
        <nav aria-label="Studio sections" className="side-nav">
          {navButton("jobs", "Jobs")}
          {navButton("datasets", "Datasets")}
          {navButton("schedules", "Schedules")}
          {navButton("monitors", "Monitors")}
          <a className="nav-link" href="/openapi.json">
            OpenAPI
          </a>
        </nav>
        <div className="sidebar-foot">
          <span className="health">
            <span
              data-testid="health-dot"
              className={`health-dot ${healthy === null ? "" : healthy ? "ok" : "bad"}`}
              aria-hidden="true"
            />
            <span>{healthLabel}</span>
          </span>
          <button
            type="button"
            className="btn btn-quiet theme-toggle"
            data-testid="theme-toggle"
            aria-label={
              theme === "dark" ? "Switch to light theme" : "Switch to dark theme"
            }
            aria-pressed={theme === "light"}
            onClick={toggleTheme}
          >
            {theme === "dark" ? "\u2600\uFE0E Light" : "\u263E\uFE0E Dark"}
          </button>
        </div>
      </aside>

      <div className="workspace">
        <header className="topbar">
          <h1 className="screen-title">{SCREEN_TITLES[screen]}</h1>
          <form
            className="token-form"
            onSubmit={(e) => {
              e.preventDefault();
              saveToken();
            }}
          >
            <label htmlFor="token-input">API token</label>
            <input
              id="token-input"
              data-testid="token-input"
              type="password"
              autoComplete="off"
              value={tokenDraft}
              onChange={(e) => setTokenDraft(e.target.value)}
              placeholder="nyx_… (blank = loopback owner mode)"
            />
            <button
              type="submit"
              className="btn btn-small"
              data-testid="token-save"
            >
              Save
            </button>
            <button
              type="button"
              className="btn btn-quiet btn-small"
              data-testid="token-clear"
              onClick={clearSavedToken}
            >
              Clear
            </button>
          </form>
        </header>

        <main>
          {screen === "jobs" && <JobsScreen onNavigate={setScreen} />}
          {screen === "datasets" && <DatasetsScreen onNavigate={setScreen} />}
          {screen === "schedules" && <SchedulesScreen />}
          {screen === "monitors" && <MonitorsScreen />}
        </main>
      </div>
    </div>
  );
}
