/**
 * Nyx TypeScript SDK (Phase 0 stub).
 *
 * Binary discovery is locked (api-spec §6): `$NYX_BINARY`, else `nyx` on
 * PATH, else remote-only mode against `nyx serve`. No binary is bundled
 * into the npm artefact in v1, and the SDK never touches the database.
 *
 * Publication name decided 13 Dec 2026: `@nyx-js/sdk` under the owner's
 * `nyx-js` npm org (docs/phase0/publishing-names.md). The package stays
 * `private` until the pre-publication trademark clearance gate.
 */

export interface NyxOptions {
  /** Remote `nyx serve` base URL. Omit for local-binary mode. */
  url?: string;
  /** API key for a server principal. */
  key?: string;
  /** Environment map override (tests). Defaults to `process.env`. */
  env?: Record<string, string | undefined>;
}

/** Error mirroring the engine's `configuration_required` discipline. */
export class NyxNotConfiguredError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "NyxNotConfiguredError";
  }
}

/**
 * Locate the `nyx` binary. In Node this is a placeholder for the
 * Phase 2 launcher (which uses `child_process`); the discovery contract
 * — env override, then PATH, then remote-only — is the locked part.
 */
export function findBinary(
  env: Record<string, string | undefined> = {},
): string | undefined {
  const override = env["NYX_BINARY"];
  if (override) return override;
  return "nyx";
}

export class Nyx {
  readonly #url?: string;
  readonly #key?: string;
  readonly #binary?: string;

  constructor(options: NyxOptions = {}) {
    this.#url = options.url;
    this.#key = options.key;
    this.#binary = options.url ? undefined : findBinary(options.env ?? {});
  }

  /** Discovered local binary path/name, when in local-binary mode. */
  get binary(): string | undefined {
    return this.#binary;
  }

  /**
   * Scrape one URL. Phase 0 stub: remote mode and the generated client
   * land in Phase 2 (api-spec §6); fail loudly until then.
   */
  async scrape(_url: string): Promise<never> {
    if (this.#url) {
      throw new NyxNotConfiguredError(
        "remote mode requires a running `nyx serve` client (Phase 2)",
      );
    }
    throw new NyxNotConfiguredError(
      "local-binary mode is not wired in the Phase 0 stub; see docs/phase0/PHASE0.md",
    );
  }
}
