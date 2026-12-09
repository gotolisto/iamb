// The edge function `play-verify` (migration 25): checks a Google Play purchase of Merino with
// Google Play's Developer API, and records what Google says with `api_service.play_record`. A
// phone's word about what it bought is never recorded as such.
//
// Two callers:
//  - **A phone** (after a purchase, after signing in, once a day): `POST` with the user's access
//    token (`Authorization: Bearer …`) and `{"purchase_token": "…", "product": "merino"}`. The
//    function asks the authentication service who the token belongs to (an ended session is
//    refused), asks Google about the purchase, records it for that account, acknowledges it if the
//    app has not, and answers `{"error": null, "plan": "merino" | null, "ends_at": …}`. A token
//    another account claimed first is refused (`409`, `taken`).
//  - **The database's sweep** (hourly, `iamb_private.play_sweep`): `POST` with the header
//    `x-iamb-play`. The function holds no copy of that secret: it hands it to
//    `api_service.play_due`, which refuses a wrong one and answers the tokens to check again. A
//    token Google no longer knows is recorded as expired.
//
// The log keeps account ids, Google's states and HTTP statuses, never a purchase token.
//
// Kept apart from `index.ts` (Deno's server) so that it runs under Node's test runner too.

import { signJwt } from "../push-wake/wake.ts";

export interface Env {
  /** The project's address (`SUPABASE_URL`). */
  supabaseUrl: string;
  /** The public key (`SUPABASE_ANON_KEY`), for asking the authentication service about a token. */
  publicKey: string;
  /** The service key (`SUPABASE_SERVICE_ROLE_KEY`): only for `api_service`. */
  serviceKey: string;
  /** The JSON key of the service account Play Console lets read the app's purchases. */
  serviceAccount: string;
  /** The Android app's package name. */
  packageName: string;
}

export interface Tools {
  fetch: typeof fetch;
  /** Milliseconds since 1970. */
  now: () => number;
  log: (line: Record<string, unknown>) => void;
}

interface ServiceAccount {
  client_email: string;
  private_key: string;
}

/** What Google Play says about a purchase token. */
type Lookup =
  | { kind: "ok"; state: string; expires: number | null; test: boolean; acknowledged: boolean }
  | { kind: "not_found" }
  | { kind: "failed"; status: number };

interface Recorded {
  error: string | null;
  plan?: string | null;
  ends_at?: number | null;
}

const PRODUCT = "merino";
const SCOPE = "https://www.googleapis.com/auth/androidpublisher";
const TOKEN_URL = "https://oauth2.googleapis.com/token";
const API = "https://androidpublisher.googleapis.com/androidpublisher/v3/applications";
/** How long one sweep keeps checking. */
const SWEEP_FOR_MS = 50_000;
const BATCH = 50;
const TOKEN_SHAPE = /^[A-Za-z0-9._:-]{1,4096}$/;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** A Google access token for the Developer API, kept for the life of the function's instance. */
let cached: { token: string; until: number; account: string } | null = null;

export async function handle(req: Request, env: Env, tools: Tools): Promise<Response> {
  if (req.method !== "POST") {
    return new Response(null, { status: 405 });
  }
  const secret = req.headers.get("x-iamb-play");
  if (secret) {
    return await sweep(secret, env, tools);
  }
  return await claim(req, env, tools);
}

// ----- A phone's claim -----

async function claim(req: Request, env: Env, tools: Tools): Promise<Response> {
  const bearer = /^Bearer\s+(\S+)$/i.exec(req.headers.get("authorization") ?? "")?.[1];
  if (!bearer) {
    return Response.json({ error: "session_refused" }, { status: 401 });
  }
  const user = await whoIs(bearer, env, tools);
  if (user === null) {
    return Response.json({ error: "session_refused" }, { status: 401 });
  }

  let body: { purchase_token?: unknown; product?: unknown };
  try {
    body = await req.json();
  } catch {
    return Response.json({ error: "invalid" }, { status: 400 });
  }
  const token = body.purchase_token;
  if (typeof token !== "string" || !TOKEN_SHAPE.test(token) || body.product !== PRODUCT) {
    return Response.json({ error: "invalid" }, { status: 400 });
  }

  const account = parseAccount(env.serviceAccount);
  if (account === null) {
    tools.log({ event: "play_not_configured" });
    return Response.json({ error: "not_configured" }, { status: 503 });
  }
  const found = await lookup(account, token, env, tools);
  if (found.kind === "not_found") {
    tools.log({ event: "claim_unknown_token", user });
    return Response.json({ error: "invalid" }, { status: 400 });
  }
  if (found.kind === "failed") {
    return found.status === 400
      ? Response.json({ error: "invalid" }, { status: 400 })
      : Response.json({ error: "google" }, { status: 502 });
  }

  const rec = await rpc<Recorded>(env, tools, "play_record", {
    p_user: user,
    p_token: token,
    p_product: PRODUCT,
    p_state: found.state,
    p_expires: found.expires,
    p_test: found.test,
  });
  if (rec.error === "taken") {
    tools.log({ event: "claim_taken", user });
    return Response.json({ error: "taken" }, { status: 409 });
  }
  if (rec.error !== null) {
    tools.log({ event: "play_record_failed", error: rec.error });
    return Response.json({ error: "failed" }, { status: 500 });
  }
  if (!found.acknowledged && rec.plan === PRODUCT) {
    await acknowledge(account, token, env, tools);
  }
  tools.log({ event: "claim", user, state: found.state, plan: rec.plan ?? null, test: found.test });
  return Response.json({ error: null, plan: rec.plan ?? null, ends_at: rec.ends_at ?? null });
}

/** The account a user's access token belongs to, from the authentication service; null if refused. */
async function whoIs(bearer: string, env: Env, tools: Tools): Promise<string | null> {
  const res = await tools.fetch(`${env.supabaseUrl}/auth/v1/user`, {
    headers: { "apikey": env.publicKey || env.serviceKey, "Authorization": `Bearer ${bearer}` },
  });
  if (!res.ok) {
    return null;
  }
  try {
    const body = await res.json() as { id?: unknown };
    return typeof body.id === "string" && UUID.test(body.id) ? body.id : null;
  } catch {
    return null;
  }
}

// ----- The database's sweep -----

async function sweep(secret: string, env: Env, tools: Tools): Promise<Response> {
  const started = tools.now();
  let checked = 0;
  let failed = 0;
  let account: ServiceAccount | null = null;
  while (tools.now() - started < SWEEP_FOR_MS) {
    const due = await rpc<{ error: string | null; due?: string[] }>(env, tools, "play_due", { p_secret: secret, p_limit: BATCH });
    if (due.error === "forbidden") {
      return new Response(null, { status: 403 });
    }
    if (due.error !== null) {
      tools.log({ event: "play_due_failed", error: due.error });
      return new Response(null, { status: 500 });
    }
    const tokens = due.due ?? [];
    if (tokens.length > 0) {
      account ??= parseAccount(env.serviceAccount);
      if (account === null) {
        tools.log({ event: "play_not_configured", due: tokens.length });
        return new Response(null, { status: 500 });
      }
    }
    for (const token of tokens) {
      const found = await lookup(account!, token, env, tools);
      if (found.kind === "failed") {
        failed++;
        continue;
      }
      // A token Google no longer knows (refunded and revoked, or long expired) gives nothing.
      const args = found.kind === "ok"
        ? { p_state: found.state, p_expires: found.expires, p_test: found.test }
        : { p_state: "SUBSCRIPTION_STATE_EXPIRED", p_expires: tools.now(), p_test: false };
      const rec = await rpc<Recorded>(env, tools, "play_record", { p_user: null, p_token: token, p_product: PRODUCT, ...args });
      if (rec.error !== null) {
        tools.log({ event: "play_record_failed", error: rec.error });
        failed++;
        continue;
      }
      checked++;
    }
    if (tokens.length < BATCH) break;
  }
  tools.log({ event: "sweep", checked, failed });
  return Response.json({ checked, failed });
}

// ----- Google Play -----

/** Asks Google Play about a subscription purchase (purchases.subscriptionsv2.get). */
async function lookup(account: ServiceAccount, token: string, env: Env, tools: Tools): Promise<Lookup> {
  const url = `${API}/${encodeURIComponent(env.packageName)}/purchases/subscriptionsv2/tokens/${encodeURIComponent(token)}`;
  for (let attempt = 0; attempt < 2; attempt++) {
    let access: string;
    try {
      access = await accessToken(account, tools);
    } catch {
      return { kind: "failed", status: 0 };
    }
    const res = await tools.fetch(url, { headers: { "Authorization": `Bearer ${access}` } });
    if (res.status === 401 && attempt === 0) {
      cached = null; // An expired access token: get a new one and try once more.
      continue;
    }
    // Only these mean Google does not know the token. Any other refusal (a 400 included, which a
    // wrong package name also gives) changes nothing: a sweep must not end everybody's Merino.
    if (res.status === 404 || res.status === 410) {
      return { kind: "not_found" };
    }
    if (!res.ok) {
      tools.log({ event: "google_play_failed", status: res.status });
      return { kind: "failed", status: res.status };
    }
    const body = await res.json() as {
      subscriptionState?: string;
      acknowledgementState?: string;
      testPurchase?: unknown;
      lineItems?: { productId?: string; expiryTime?: string }[];
    };
    const items = (body.lineItems ?? []).filter((i) => i.productId === PRODUCT);
    if (items.length === 0 || typeof body.subscriptionState !== "string") {
      return { kind: "not_found" };
    }
    const times = items.map((i) => Date.parse(i.expiryTime ?? "")).filter((t) => Number.isFinite(t));
    return {
      kind: "ok",
      state: body.subscriptionState,
      expires: times.length > 0 ? Math.max(...times) : null,
      test: body.testPurchase !== undefined && body.testPurchase !== null,
      acknowledged: body.acknowledgementState === "ACKNOWLEDGEMENT_STATE_ACKNOWLEDGED",
    };
  }
  return { kind: "failed", status: 401 };
}

/** Acknowledges a purchase the app has not (Google refunds one that is not within three days). */
async function acknowledge(account: ServiceAccount, token: string, env: Env, tools: Tools): Promise<void> {
  const url = `${API}/${encodeURIComponent(env.packageName)}/purchases/subscriptions/${PRODUCT}/tokens/${
    encodeURIComponent(token)
  }:acknowledge`;
  try {
    const access = await accessToken(account, tools);
    const res = await tools.fetch(url, {
      method: "POST",
      headers: { "Authorization": `Bearer ${access}`, "Content-Type": "application/json" },
      body: "{}",
    });
    if (!res.ok) tools.log({ event: "acknowledge_failed", status: res.status });
  } catch {
    tools.log({ event: "acknowledge_failed", status: 0 });
  }
}

/** An OAuth access token for the Developer API from the service account (a signed JWT, RFC 7523). */
async function accessToken(account: ServiceAccount, tools: Tools): Promise<string> {
  const now = tools.now();
  if (cached && cached.account === account.client_email && cached.until > now + 60_000) {
    return cached.token;
  }
  const iat = Math.floor(now / 1000);
  const assertion = await signJwt(
    { alg: "RS256", typ: "JWT" },
    { iss: account.client_email, scope: SCOPE, aud: TOKEN_URL, iat, exp: iat + 3600 },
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

function parseAccount(json: string): ServiceAccount | null {
  try {
    const a = JSON.parse(json) as Partial<ServiceAccount>;
    if (typeof a.client_email === "string" && typeof a.private_key === "string") {
      return { client_email: a.client_email, private_key: a.private_key };
    }
  } catch {
    // Not JSON: reported by the caller as not configured.
  }
  return null;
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

/** For the tests: forget the cached access token. */
export function resetForTests(): void {
  cached = null;
}
