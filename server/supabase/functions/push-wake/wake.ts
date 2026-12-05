// The edge function `push-wake` (ADR-0036 point 5): sends an empty Firebase Cloud Messaging data
// message ("sync") to every device the database says is due, and nothing else.
//
// The database calls this function through pg_net after a write commits (migration 24,
// `iamb_private.push_poke`), with the header `x-iamb-wake`. The function holds no copy of that
// secret: it hands the header to `api_service.push_take`, which refuses a wrong one, so a call from
// anybody else does nothing. Then it sends the due devices' messages with the Firebase service
// account (the secret `FIREBASE_SERVICE_ACCOUNT`, next to the service key) and asks again until
// nothing is due within the next 15 seconds (a device is woken at most once every five seconds).
// A token Firebase reports as unregistered is deleted (`api_service.push_forget`).
//
// The message carries no row, id, name or text: only `{"sync": "1"}`, with the collapse key `sync`
// so that a phone that is offline gets one message, not one per change. The log keeps device ids
// and FCM status codes, never tokens.
//
// Kept apart from `index.ts` (Deno's server) so that it runs under Node's test runner too.

export interface Env {
  /** The project's address (`SUPABASE_URL`). */
  supabaseUrl: string;
  /** The service key (`SUPABASE_SERVICE_ROLE_KEY`): only for `api_service`. */
  serviceKey: string;
  /** The Firebase service account's JSON key (`FIREBASE_SERVICE_ACCOUNT`). */
  serviceAccount: string;
}

export interface Tools {
  fetch: typeof fetch;
  /** Milliseconds since 1970. */
  now: () => number;
  sleep: (ms: number) => Promise<void>;
  log: (line: Record<string, unknown>) => void;
}

interface Due {
  device: string;
  token: string;
}

interface Take {
  error: string | null;
  due?: Due[];
  next_in?: number | null;
}

interface ServiceAccount {
  client_email: string;
  private_key: string;
  project_id: string;
}

/** How long one call keeps asking for due devices. */
const RUN_FOR_MS = 60_000;
/** A device due later than this is left to the next poke or the sweep. */
const WAIT_AT_MOST_MS = 15_000;
const BATCH = 100;
const FCM_SCOPE = "https://www.googleapis.com/auth/firebase.messaging";
const TOKEN_URL = "https://oauth2.googleapis.com/token";

/** A Google access token, kept for the life of the function's instance. */
let cached: { token: string; until: number; account: string } | null = null;

export async function handle(req: Request, env: Env, tools: Tools): Promise<Response> {
  if (req.method !== "POST") {
    return new Response(null, { status: 405 });
  }
  const secret = req.headers.get("x-iamb-wake");
  if (!secret) {
    return new Response(null, { status: 403 });
  }
  const started = tools.now();
  let sent = 0;
  let failed = 0;
  let account: ServiceAccount | null = null;
  while (true) {
    const take = await rpc<Take>(env, tools, "push_take", { p_secret: secret, p_limit: BATCH });
    if (take.error === "forbidden") {
      return new Response(null, { status: 403 });
    }
    if (take.error !== null) {
      tools.log({ event: "push_take_failed", error: take.error });
      return new Response(null, { status: 500 });
    }
    const due = take.due ?? [];
    if (due.length > 0) {
      account ??= parseAccount(env.serviceAccount);
      if (account === null) {
        tools.log({ event: "push_not_configured", due: due.length });
        return new Response(null, { status: 500 });
      }
      try {
        for (const d of due) {
          if (await send(account, d, env, tools)) sent++;
          else failed++;
        }
      } catch (e) {
        // No access token from Google, or no network: these devices sync at their next round.
        tools.log({ event: "push_send_failed", error: e instanceof Error ? e.message : "unknown" });
        return new Response(null, { status: 502 });
      }
    }
    const next = take.next_in;
    if (due.length === BATCH) continue;
    if (next === null || next === undefined || next > WAIT_AT_MOST_MS) break;
    if (tools.now() + next - started > RUN_FOR_MS) break;
    await tools.sleep(next + 50);
  }
  return Response.json({ sent, failed });
}

/** Sends one device its message. Answers whether Firebase took it. */
async function send(account: ServiceAccount, d: Due, env: Env, tools: Tools): Promise<boolean> {
  const message = {
    message: {
      token: d.token,
      data: { sync: "1" },
      android: { priority: "HIGH", collapse_key: "sync", ttl: "600s" },
    },
  };
  const url = `https://fcm.googleapis.com/v1/projects/${encodeURIComponent(account.project_id)}/messages:send`;
  for (let attempt = 0; attempt < 2; attempt++) {
    const access = await accessToken(account, tools);
    const res = await tools.fetch(url, {
      method: "POST",
      headers: { "Authorization": `Bearer ${access}`, "Content-Type": "application/json" },
      body: JSON.stringify(message),
    });
    const code = res.ok ? null : await fcmCode(res);
    tools.log({ event: "push", device: d.device, status: res.status, code });
    if (res.ok) return true;
    if (code === "UNREGISTERED" || code === "SENDER_ID_MISMATCH" || res.status === 404) {
      await rpc(env, tools, "push_forget", { p_device: d.device, p_token: d.token });
      return false;
    }
    if (res.status === 401) {
      cached = null; // An expired access token: get a new one and try once more.
      continue;
    }
    if ((res.status === 429 || res.status >= 500) && attempt === 0) {
      await tools.sleep(1000);
      continue;
    }
    return false;
  }
  return false;
}

/** FCM's error code (`details[].errorCode`), or the status name. Never the request's token. */
async function fcmCode(res: Response): Promise<string | null> {
  try {
    const body = await res.json() as {
      error?: { status?: string; details?: { errorCode?: string }[] };
    };
    const detail = body.error?.details?.find((x) => typeof x.errorCode === "string");
    return detail?.errorCode ?? body.error?.status ?? null;
  } catch {
    return null;
  }
}

async function rpc<T>(env: Env, tools: Tools, name: string, args: Record<string, unknown>): Promise<T> {
  const res = await tools.fetch(`${env.supabaseUrl}/rest/v1/rpc/${name}`, {
    method: "POST",
    headers: {
      "apikey": env.serviceKey,
      "Authorization": `Bearer ${env.serviceKey}`,
      "Content-Type": "application/json",
      "Content-Profile": "api_service",
      "Accept-Profile": "api_service",
    },
    body: JSON.stringify(args),
  });
  if (!res.ok) {
    return { error: `http_${res.status}` } as T;
  }
  return await res.json() as T;
}

function parseAccount(json: string): ServiceAccount | null {
  try {
    const a = JSON.parse(json) as Partial<ServiceAccount>;
    if (typeof a.client_email === "string" && typeof a.private_key === "string" && typeof a.project_id === "string") {
      return { client_email: a.client_email, private_key: a.private_key, project_id: a.project_id };
    }
  } catch {
    // Not JSON: reported by the caller as not configured.
  }
  return null;
}

/** An OAuth access token for FCM from the service account (a signed JWT, RFC 7523). */
async function accessToken(account: ServiceAccount, tools: Tools): Promise<string> {
  const now = tools.now();
  if (cached && cached.account === account.client_email && cached.until > now + 60_000) {
    return cached.token;
  }
  const iat = Math.floor(now / 1000);
  const assertion = await signJwt(
    { alg: "RS256", typ: "JWT" },
    { iss: account.client_email, scope: FCM_SCOPE, aud: TOKEN_URL, iat, exp: iat + 3600 },
    account.private_key,
  );
  const res = await tools.fetch(TOKEN_URL, {
    method: "POST",
    headers: { "Content-Type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams({ grant_type: "urn:ietf:params:oauth:grant-type:jwt-bearer", assertion }).toString(),
  });
  if (!res.ok) {
    tools.log({ event: "google_token_failed", status: res.status });
    throw new Error(`google token: HTTP ${res.status}`);
  }
  const body = await res.json() as { access_token: string; expires_in: number };
  cached = { token: body.access_token, until: now + body.expires_in * 1000, account: account.client_email };
  return body.access_token;
}

export async function signJwt(header: object, claims: object, pem: string): Promise<string> {
  const der = pemToDer(pem);
  const key = await crypto.subtle.importKey(
    "pkcs8",
    der,
    { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
    false,
    ["sign"],
  );
  const input = `${base64url(JSON.stringify(header))}.${base64url(JSON.stringify(claims))}`;
  const signature = await crypto.subtle.sign("RSASSA-PKCS1-v1_5", key, new TextEncoder().encode(input));
  return `${input}.${base64url(new Uint8Array(signature))}`;
}

function pemToDer(pem: string): ArrayBuffer {
  const b64 = pem.replace(/-----(BEGIN|END) PRIVATE KEY-----/g, "").replace(/\s+/g, "");
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out.buffer;
}

export function base64url(data: string | Uint8Array): string {
  const bytes = typeof data === "string" ? new TextEncoder().encode(data) : data;
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/** For the tests: forget the cached access token. */
export function resetForTests(): void {
  cached = null;
}
