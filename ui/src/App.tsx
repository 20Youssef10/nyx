import { Fragment, useCallback, useEffect, useRef, useState } from "react";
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

type Screen = "jobs" | "datasets" | "schedules" | "monitors";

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

// ------------------------------------------------------------------ Jobs

function JobsScreen() {
  const [jobs, setJobs] = useState<JobStatus[]>([]);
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
      <h2 id="jobs-heading">Jobs</h2>
      <ErrorBanner error={error} />
      <table>
        <thead>
          <tr>
            <th scope="col">ID</th>
            <th scope="col">Op</th>
            <th scope="col">State</th>
            <th scope="col">Pages</th>
            <th scope="col">Created</th>
          </tr>
        </thead>
        <tbody>
          {jobs.map((job) => (
            <tr
              key={job.id}
              data-testid="job-row"
              data-id={job.id}
              className={selected?.id === job.id ? "selected" : undefined}
              onClick={() => setSelected(job)}
            >
              <td>{job.id}</td>
              <td>{job.op}</td>
              <td>{job.state}</td>
              <td>{job.stats?.pages ?? 0}</td>
              <td>{job.created_at}</td>
            </tr>
          ))}
          {jobs.length === 0 && (
            <tr>
              <td colSpan={5}>No jobs yet.</td>
            </tr>
          )}
        </tbody>
      </table>

      {selected && (
        <div className="panel" aria-label="Job detail">
          <h3>
            {selected.id} — {selected.state}
            {polling ? " (polling)" : ""}
          </h3>
          <button type="button" data-testid="job-cancel" onClick={() => void cancel()}>
            Cancel job
          </button>
          <h4>Spec</h4>
          <pre>{JSON.stringify(selected.spec, null, 2)}</pre>
          <h4>Events</h4>
          <pre data-testid="job-events" className="events-box">
            {events.length ? events.join("\n") : "(no events yet)"}
          </pre>
        </div>
      )}
    </section>
  );
}

// ------------------------------------------------------------------ Datasets

function DatasetsScreen() {
  const [datasets, setDatasets] = useState<Dataset[]>([]);
  const [selected, setSelected] = useState<Dataset | null>(null);
  const [items, setItems] = useState<DatasetItem[]>([]);
  const [format, setFormat] = useState("csv");
  const [exportJob, setExportJob] = useState<string | null>(null);
  const [error, setError] = useState<unknown>(null);

  const load = useCallback(async () => {
    try {
      setDatasets(await apiJson<Dataset[]>("/v1/datasets"));
      setError(null);
    } catch (e) {
      setError(e);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const open = async (ds: Dataset) => {
    setSelected(ds);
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
    }
  };

  const doExport = async () => {
    if (!selected) return;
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
    }
  };

  return (
    <section aria-labelledby="datasets-heading">
      <h2 id="datasets-heading">Datasets</h2>
      <ErrorBanner error={error} />
      <table>
        <thead>
          <tr>
            <th scope="col">Name</th>
            <th scope="col">Items</th>
            <th scope="col">Created</th>
          </tr>
        </thead>
        <tbody>
          {datasets.map((ds) => (
            <tr
              key={ds.id}
              data-testid="dataset-row"
              data-id={ds.id}
              className={selected?.id === ds.id ? "selected" : undefined}
              onClick={() => void open(ds)}
            >
              <td>{ds.name}</td>
              <td>{ds.item_count}</td>
              <td>{ds.created_at}</td>
            </tr>
          ))}
          {datasets.length === 0 && (
            <tr>
              <td colSpan={3}>No datasets yet.</td>
            </tr>
          )}
        </tbody>
      </table>

      {selected && (
        <div className="panel" aria-label="Dataset detail">
          <h3>{selected.name}</h3>
          <label htmlFor="export-format">Export format</label>{" "}
          <select
            id="export-format"
            data-testid="dataset-export-format"
            value={format}
            onChange={(e) => setFormat(e.target.value)}
          >
            <option value="jsonl">jsonl</option>
            <option value="csv">csv</option>
            <option value="parquet">parquet</option>
          </select>{" "}
          <button type="button" data-testid="dataset-export-btn" onClick={() => void doExport()}>
            Export
          </button>
          {exportJob && <span> export job: {exportJob}</span>}
          <table>
            <thead>
              <tr>
                <th scope="col">Seq</th>
                <th scope="col">URL</th>
                <th scope="col">Snapshot</th>
                <th scope="col">Payload</th>
              </tr>
            </thead>
            <tbody>
              {items.map((item) => (
                <tr key={`${item.seq}-${item.url}`}>
                  <td>{item.seq}</td>
                  <td>{item.url}</td>
                  <td>{item.snapshot_id}</td>
                  <td>
                    <details>
                      <summary>payload</summary>
                      <pre>{JSON.stringify(item.payload ?? null, null, 2)}</pre>
                    </details>
                  </td>
                </tr>
              ))}
              {items.length === 0 && (
                <tr>
                  <td colSpan={4}>No items.</td>
                </tr>
              )}
            </tbody>
          </table>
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
      <h2 id="schedules-heading">Schedules</h2>
      <ErrorBanner error={error} />
      <form
        className="panel"
        onSubmit={(e) => {
          e.preventDefault();
          void create();
        }}
      >
        <div>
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
        </div>
        <div>
          <label htmlFor="schedule-cron">Cron</label>
          <input
            id="schedule-cron"
            data-testid="schedule-cron"
            value={cron}
            onChange={(e) => setCron(e.target.value)}
          />{" "}
          {CRON_PRESETS.map(([label, expr]) => (
            <button
              key={expr}
              type="button"
              onClick={() => setCron(expr)}
            >
              {label}
            </button>
          ))}
        </div>
        <div>
          <label htmlFor="schedule-dataset">Dataset (optional)</label>
          <input
            id="schedule-dataset"
            data-testid="schedule-dataset"
            value={dataset}
            onChange={(e) => setDataset(e.target.value)}
          />
        </div>
        <div>
          <label htmlFor="schedule-spec">Spec JSON (advanced)</label>
          <textarea
            id="schedule-spec"
            data-testid="schedule-spec"
            rows={4}
            value={specText}
            onChange={(e) => setSpecText(e.target.value)}
          />
        </div>
        {formError && (
          <p role="alert" className="error-banner">
            {formError}
          </p>
        )}
        <button type="submit" data-testid="schedule-create">
          Create schedule
        </button>
      </form>

      <table>
        <thead>
          <tr>
            <th scope="col">ID</th>
            <th scope="col">Op</th>
            <th scope="col">Cron</th>
            <th scope="col">Dataset</th>
            <th scope="col">Next due</th>
            <th scope="col">Actions</th>
          </tr>
        </thead>
        <tbody>
          {schedules.map((s) => (
            <tr key={s.id} data-testid="schedule-row" data-id={s.id}>
              <td>{s.id}</td>
              <td>{s.op}</td>
              <td>{s.cron}</td>
              <td>{s.dataset ?? ""}</td>
              <td>{s.next_due ?? ""}</td>
              <td>
                <button type="button" onClick={() => void remove(s.id)}>
                  Delete
                </button>
              </td>
            </tr>
          ))}
          {schedules.length === 0 && (
            <tr>
              <td colSpan={6}>No schedules yet.</td>
            </tr>
          )}
        </tbody>
      </table>
    </section>
  );
}

// ------------------------------------------------------------------ Monitors

function MonitorsScreen() {
  const [monitors, setMonitors] = useState<Monitor[]>([]);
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
      <h2 id="monitors-heading">Monitors</h2>
      <ErrorBanner error={error} />
      <form
        className="panel"
        onSubmit={(e) => {
          e.preventDefault();
          void create();
        }}
      >
        <div>
          <label htmlFor="monitor-targets">Targets (one URL per line)</label>
          <textarea
            id="monitor-targets"
            data-testid="monitor-targets"
            rows={3}
            value={targetsText}
            onChange={(e) => setTargetsText(e.target.value)}
          />
        </div>
        <div>
          <label htmlFor="monitor-threshold">Threshold</label>
          <input
            id="monitor-threshold"
            data-testid="monitor-threshold"
            type="number"
            min={0}
            value={threshold}
            onChange={(e) => setThreshold(Number(e.target.value))}
          />{" "}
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
        </div>
        <button type="submit" data-testid="monitor-create">
          Create monitor
        </button>
      </form>

      <table>
        <thead>
          <tr>
            <th scope="col">ID</th>
            <th scope="col">Targets</th>
            <th scope="col">Threshold</th>
            <th scope="col">Diffs</th>
          </tr>
        </thead>
        <tbody>
          {monitors.map((m) => (
            <Fragment key={m.id}>
              <tr data-testid="monitor-row" data-id={m.id}>
                <td>{m.id}</td>
                <td>{m.targets.join(", ")}</td>
                <td>{m.threshold ?? ""}</td>
                <td>
                  <button type="button" onClick={() => void toggleDiffs(m.id)}>
                    {expanded[m.id] ? "Hide diffs" : "Show diffs"}
                  </button>
                </td>
              </tr>
              {expanded[m.id] && (
                <tr>
                  <td colSpan={4}>
                    {(expanded[m.id] as DiffEvent[]).length === 0 ? (
                      <span>No diffs recorded.</span>
                    ) : (
                      <ul>
                        {(expanded[m.id] as DiffEvent[]).map((d) => (
                          <li key={d.id}>
                            {d.url} — distance {d.simhash_distance} ({d.created_at})
                          </li>
                        ))}
                      </ul>
                    )}
                  </td>
                </tr>
              )}
            </Fragment>
          ))}
          {monitors.length === 0 && (
            <tr>
              <td colSpan={4}>No monitors yet.</td>
            </tr>
          )}
        </tbody>
      </table>
    </section>
  );
}

// ------------------------------------------------------------------ App shell

export default function App() {
  const [screen, setScreen] = useState<Screen>("jobs");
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
      data-testid={`nav-${target}`}
      aria-current={screen === target ? "page" : undefined}
      className={screen === target ? "nav-active" : undefined}
      onClick={() => setScreen(target)}
    >
      {label}
    </button>
  );

  return (
    <div className="app">
      <header>
        <h1>
          Nyx Studio{" "}
          <span
            data-testid="health-dot"
            className={`health-dot ${healthy === null ? "" : healthy ? "ok" : "bad"}`}
            title={healthy ? "server healthy" : "server unreachable"}
          />
        </h1>
        <nav aria-label="Studio sections">
          {navButton("jobs", "Jobs")}
          {navButton("datasets", "Datasets")}
          {navButton("schedules", "Schedules")}
          {navButton("monitors", "Monitors")}
          <a href="/openapi.json">OpenAPI</a>
        </nav>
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
          <button type="submit" data-testid="token-save">
            Save
          </button>
          <button type="button" data-testid="token-clear" onClick={clearSavedToken}>
            Clear
          </button>
        </form>
      </header>

      <main>
        {screen === "jobs" && <JobsScreen />}
        {screen === "datasets" && <DatasetsScreen />}
        {screen === "schedules" && <SchedulesScreen />}
        {screen === "monitors" && <MonitorsScreen />}
      </main>
    </div>
  );
}
