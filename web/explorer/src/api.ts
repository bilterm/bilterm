// Talks to the loopback server. The one-time nonce in the URL is exchanged once for a scoped token that
// lives only in this closure (never in storage, the URL, or the DOM). `fetch` is injected for tests.
import type { Graph, Target } from "./model.ts";
import { parseGraph } from "./model.ts";

export type Fetch = (url: string, init: { method: string; headers: Record<string, string>; body: string }) => Promise<{ ok: boolean; status: number; json(): Promise<unknown> }>;

export class ApiError extends Error {
  readonly fatal: boolean;
  constructor(message: string, fatal: boolean) {
    super(message);
    this.fatal = fatal;
  }
}

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null;

export interface Api {
  /** `null` means the host reported no change since `epoch`. */
  graph(): Promise<Graph | null>;
  focus(t: Target): Promise<void>;
}

export async function connect(nonce: string | null, f: Fetch): Promise<Api> {
  if (!nonce) throw new ApiError("This page was opened without a link code. Reopen it with :explorer.", true);
  const j = await post(f, "session", {}, { nonce });
  const token = isObj(j) && typeof j["token"] === "string" ? j["token"] : null;
  if (!token) throw new ApiError("The host did not accept the link code. Reopen with :explorer.", true);
  let id = 1;
  let epoch: string | null = null;
  const rpc = async (method: string, params: Record<string, unknown>): Promise<unknown> => {
    const r = await post(f, "rpc", { Authorization: `Bearer ${token}` }, { jsonrpc: "2.0", id: id++, method, params });
    if (isObj(r) && isObj(r["error"])) {
      throw new ApiError(typeof r["error"]["message"] === "string" ? r["error"]["message"] : "request failed", false);
    }
    return isObj(r) ? r["result"] : null;
  };
  return {
    async graph() {
      const res = await rpc("explorer.graph", epoch ? { since: epoch } : {});
      if (isObj(res) && res["unchanged"] === true) return null;
      const g = parseGraph(res);
      if (!g) throw new ApiError("The host sent a graph this page does not understand.", false);
      epoch = g.epoch;
      return g;
    },
    async focus(t) {
      await rpc("explorer.focus", t.window === undefined ? { session: t.session } : { session: t.session, window: t.window });
    },
  };
}

async function post(f: Fetch, url: string, headers: Record<string, string>, body: unknown): Promise<unknown> {
  let r;
  try {
    r = await f(url, { method: "POST", headers: { "Content-Type": "application/json", ...headers }, body: JSON.stringify(body) });
  } catch {
    throw new ApiError("Cannot reach bilterm. Is it still running?", false);
  }
  let j: unknown = null;
  try {
    j = await r.json();
  } catch {
    /* non-JSON body: handled by status below */
  }
  if (r.status === 401 || r.status === 403) {
    const m = isObj(j) && typeof j["error"] === "string" ? j["error"] : "not authorised";
    throw new ApiError(`${m}. Reopen with :explorer.`, true);
  }
  if (!r.ok && !(isObj(j) && isObj(j["error"]))) throw new ApiError(`bilterm answered ${r.status}`, false);
  return j;
}

/** Polling delays: steady 2 s, backing off to 10 s while errors persist. */
export const nextDelay = (failures: number): number => (failures === 0 ? 2000 : Math.min(10000, 2000 * 2 ** failures));
