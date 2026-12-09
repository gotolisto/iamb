// Tests of `verify.ts` without the network: the authentication service, the database, Google's
// token endpoint and the Play Developer API are fakes.
// Run: node --experimental-strip-types --test server/supabase/functions/play-verify/verify.test.ts

import { test } from "node:test";
import assert from "node:assert/strict";
import { handle, resetForTests, type Env, type Tools } from "./verify.ts";

const SECRET = "sw33p";
const USER = "0193a7c2-0000-7000-8000-000000000001";
const TOKEN = "abcdEFGH.AO-J1Oz_token";
const PLAY = "https://androidpublisher.googleapis.com/androidpublisher/v3/applications/com.gotolisto.iamb";

async function serviceAccount(): Promise<string> {
  const pair = await crypto.subtle.generateKey(
    { name: "RSASSA-PKCS1-v1_5", modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]), hash: "SHA-256" },
    true,
    ["sign", "verify"],
  );
  const der = new Uint8Array(await crypto.subtle.exportKey("pkcs8", pair.privateKey));
  let bin = "";
  for (const b of der) bin += String.fromCharCode(b);
  const pem = `-----BEGIN PRIVATE KEY-----\n${btoa(bin).replace(/(.{64})/g, "$1\n")}\n-----END PRIVATE KEY-----\n`;
  return JSON.stringify({ client_email: "play@iamb-test.iam.gserviceaccount.com", private_key: pem });
}

interface Call {
  url: string;
  method: string;
  headers: Record<string, string>;
  body: string;
}

interface Fakes {
  /** The authentication service: the account of a bearer token, or null to refuse it. */
  user?: (bearer: string) => string | null;
  /** The Play Developer API's answer for a token. */
  play?: (token: string) => { status: number; body?: unknown };
  /** `api_service.play_record`'s answer. */
  record?: (args: Record<string, unknown>) => unknown;
  /** `play_due`'s answers, in order (then nothing). */
  due?: string[][];
}

function world(f: Fakes) {
  const calls: Call[] = [];
  const logs: Record<string, unknown>[] = [];
  const records: Record<string, unknown>[] = [];
  const dues = [...(f.due ?? [])];
  const clock = 1_800_000_000_000;
  const tools: Tools = {
    fetch: (async (input: string | URL | Request, init?: RequestInit) => {
      const url = String(input);
      const headers = Object.fromEntries(Object.entries((init?.headers ?? {}) as Record<string, string>));
      const body = String(init?.body ?? "");
      calls.push({ url, method: init?.method ?? "GET", headers, body });
      if (url === "https://example.supabase.co/auth/v1/user") {
        const bearer = headers["Authorization"].replace("Bearer ", "");
        const id = (f.user ?? (() => USER))(bearer);
        return id === null ? Response.json({ msg: "invalid JWT" }, { status: 401 }) : Response.json({ id });
      }
      if (url.endsWith("/rest/v1/rpc/play_record")) {
        const args = JSON.parse(body);
        records.push(args);
        return Response.json((f.record ?? (() => ({ error: null, plan: "merino", ends_at: args.p_expires })))(args));
      }
      if (url.endsWith("/rest/v1/rpc/play_due")) {
        if (JSON.parse(body).p_secret !== SECRET) return Response.json({ error: "forbidden" });
        return Response.json({ error: null, due: dues.shift() ?? [] });
      }
      if (url === "https://oauth2.googleapis.com/token") return Response.json({ access_token: "ya29.play", expires_in: 3600 });
      if (url.startsWith(`${PLAY}/purchases/subscriptionsv2/tokens/`)) {
        const token = decodeURIComponent(url.split("/tokens/")[1]);
        const r = (f.play ?? (() => ({ status: 200, body: active() })))(token);
        return Response.json(r.body ?? {}, { status: r.status });
      }
      if (url.startsWith(`${PLAY}/purchases/subscriptions/merino/tokens/`) && url.endsWith(":acknowledge")) {
        return new Response(null, { status: 204 });
      }
      return new Response(null, { status: 599 });
    }) as typeof fetch,
    now: () => clock,
    log: (line) => logs.push(line),
  };
  return { calls, logs, records, tools };
}

function active(over: Record<string, unknown> = {}) {
  return {
    subscriptionState: "SUBSCRIPTION_STATE_ACTIVE",
    acknowledgementState: "ACKNOWLEDGEMENT_STATE_ACKNOWLEDGED",
    lineItems: [{ productId: "merino", expiryTime: "2027-01-08T10:00:00.000Z" }],
    ...over,
  };
}

async function env(): Promise<Env> {
  return {
    supabaseUrl: "https://example.supabase.co",
    publicKey: "public",
    serviceKey: "service",
    serviceAccount: await serviceAccount(),
    packageName: "com.gotolisto.iamb",
  };
}

function claimRequest(body: unknown, bearer: string | null = "user-jwt"): Request {
  const headers: Record<string, string> = { "Content-Type": "application/json" };
  if (bearer !== null) headers["Authorization"] = `Bearer ${bearer}`;
  return new Request("https://example.supabase.co/functions/v1/play-verify", {
    method: "POST",
    headers,
    body: JSON.stringify(body),
  });
}

test("a confirmed purchase is recorded for the caller's account, with Google's state and expiry", async () => {
  resetForTests();
  const w = world({});
  const res = await handle(claimRequest({ purchase_token: TOKEN, product: "merino" }), await env(), w.tools);
  assert.equal(res.status, 200);
  assert.deepEqual(await res.json(), { error: null, plan: "merino", ends_at: Date.parse("2027-01-08T10:00:00.000Z") });
  assert.deepEqual(w.records, [{
    p_user: USER,
    p_token: TOKEN,
    p_product: "merino",
    p_state: "SUBSCRIPTION_STATE_ACTIVE",
    p_expires: Date.parse("2027-01-08T10:00:00.000Z"),
    p_test: false,
  }]);
  const record = w.calls.find((c) => c.url.endsWith("/rpc/play_record"))!;
  assert.equal(record.headers["Authorization"], "Bearer service", "the database is called with the service key");
  assert.equal(record.headers["Content-Profile"], "api_service");
  const google = w.calls.find((c) => c.url.includes("/subscriptionsv2/"))!;
  assert.equal(google.headers["Authorization"], "Bearer ya29.play");
  assert.ok(!w.calls.some((c) => c.url.endsWith(":acknowledge")), "already acknowledged by the app");
  assert.ok(!JSON.stringify(w.logs).includes(TOKEN), "the token is never logged");
});

test("the account comes from the authentication service, never from the request's body", async () => {
  resetForTests();
  const w = world({});
  await handle(claimRequest({ purchase_token: TOKEN, product: "merino", user: "someone-else" }), await env(), w.tools);
  const auth = w.calls.find((c) => c.url.endsWith("/auth/v1/user"))!;
  assert.equal(auth.headers["Authorization"], "Bearer user-jwt");
  assert.equal(auth.headers["apikey"], "public");
  assert.equal(w.records[0].p_user, USER);
});

test("no token, or a refused one: 401, and Google is not asked", async () => {
  resetForTests();
  for (const [bearer, user] of [[null, USER], ["ended", null]] as const) {
    const w = world({ user: () => user });
    const res = await handle(claimRequest({ purchase_token: TOKEN, product: "merino" }, bearer), await env(), w.tools);
    assert.equal(res.status, 401);
    assert.ok(!w.calls.some((c) => c.url.includes("googleapis.com")), "nothing asked of Google");
    assert.equal(w.records.length, 0);
  }
});

test("a token another account claimed first is refused with 409", async () => {
  resetForTests();
  const w = world({ record: () => ({ error: "taken" }) });
  const res = await handle(claimRequest({ purchase_token: TOKEN, product: "merino" }), await env(), w.tools);
  assert.equal(res.status, 409);
  assert.deepEqual(await res.json(), { error: "taken" });
});

test("nonsense, another product, or a token Google does not know: 400, nothing recorded", async () => {
  resetForTests();
  const cases: [unknown, Fakes][] = [
    [{ purchase_token: "has space", product: "merino" }, {}],
    [{ purchase_token: TOKEN, product: "cashmere" }, {}],
    [{ purchase_token: TOKEN, product: "merino" }, { play: () => ({ status: 404 }) }],
    [{ purchase_token: TOKEN, product: "merino" }, { play: () => ({ status: 400 }) }],
    [{ purchase_token: TOKEN, product: "merino" },
     { play: () => ({ status: 200, body: active({ lineItems: [{ productId: "other", expiryTime: "2027-01-01T00:00:00Z" }] }) }) }],
  ];
  for (const [body, fakes] of cases) {
    const w = world(fakes);
    const res = await handle(claimRequest(body), await env(), w.tools);
    assert.equal(res.status, 400, JSON.stringify(body));
    assert.equal(w.records.length, 0);
  }
});

test("Google failing is not a refusal: 502, nothing recorded", async () => {
  resetForTests();
  const w = world({ play: () => ({ status: 503 }) });
  const res = await handle(claimRequest({ purchase_token: TOKEN, product: "merino" }), await env(), w.tools);
  assert.equal(res.status, 502);
  assert.equal(w.records.length, 0);
});

test("a purchase the app did not acknowledge is acknowledged by the server", async () => {
  resetForTests();
  const w = world({ play: () => ({ status: 200, body: active({ acknowledgementState: "ACKNOWLEDGEMENT_STATE_PENDING" }) }) });
  const res = await handle(claimRequest({ purchase_token: TOKEN, product: "merino" }), await env(), w.tools);
  assert.equal(res.status, 200);
  const ack = w.calls.find((c) => c.url.endsWith(":acknowledge"));
  assert.ok(ack, "acknowledged");
  assert.equal(ack!.method, "POST");
});

test("a test purchase (licence tester) says so", async () => {
  resetForTests();
  const w = world({ play: () => ({ status: 200, body: active({ testPurchase: {} }) }) });
  await handle(claimRequest({ purchase_token: TOKEN, product: "merino" }), await env(), w.tools);
  assert.equal(w.records[0].p_test, true);
});

test("the sweep needs the secret, which only the database checks", async () => {
  resetForTests();
  const w = world({ due: [[TOKEN]] });
  const req = new Request("https://example.supabase.co/functions/v1/play-verify", {
    method: "POST",
    headers: { "x-iamb-play": "wrong" },
    body: "{}",
  });
  const res = await handle(req, await env(), w.tools);
  assert.equal(res.status, 403);
  assert.ok(!w.calls.some((c) => c.url.includes("googleapis.com")));
});

test("the sweep checks each due token again, for its own account; one Google no longer knows ends", async () => {
  resetForTests();
  const gone = "gone.token";
  const w = world({
    due: [[TOKEN, gone]],
    play: (t) => t === gone ? { status: 410 } : { status: 200, body: active({ subscriptionState: "SUBSCRIPTION_STATE_CANCELED" }) },
  });
  const req = new Request("https://example.supabase.co/functions/v1/play-verify", {
    method: "POST",
    headers: { "x-iamb-play": SECRET },
    body: "{}",
  });
  const res = await handle(req, await env(), w.tools);
  assert.equal(res.status, 200);
  assert.deepEqual(await res.json(), { checked: 2, failed: 0 });
  assert.deepEqual(w.records.map((r) => [r.p_user, r.p_token, r.p_state]), [
    [null, TOKEN, "SUBSCRIPTION_STATE_CANCELED"],
    [null, gone, "SUBSCRIPTION_STATE_EXPIRED"],
  ]);
  assert.ok(!w.calls.some((c) => c.url.endsWith("/auth/v1/user")), "no user token involved");
});

test("a sweep does not end anybody's Merino when Google refuses for another reason", async () => {
  resetForTests();
  const w = world({ due: [[TOKEN]], play: () => ({ status: 400 }) });
  const req = new Request("https://example.supabase.co/functions/v1/play-verify", {
    method: "POST",
    headers: { "x-iamb-play": SECRET },
    body: "{}",
  });
  const res = await handle(req, await env(), w.tools);
  assert.deepEqual(await res.json(), { checked: 0, failed: 1 });
  assert.equal(w.records.length, 0);
});

test("only POST", async () => {
  resetForTests();
  const w = world({});
  const res = await handle(new Request("https://example.supabase.co/functions/v1/play-verify"), await env(), w.tools);
  assert.equal(res.status, 405);
});
