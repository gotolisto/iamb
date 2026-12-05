// Tests of `wake.ts` without the network: the database, Google's token endpoint and FCM are fakes.
// Run: node --experimental-strip-types --test server/supabase/functions/push-wake/wake.test.ts

import { test } from "node:test";
import assert from "node:assert/strict";
import { base64url, handle, resetForTests, type Env, type Tools } from "./wake.ts";

const SECRET = "s3cret";

async function serviceAccount(): Promise<{ json: string; publicKey: CryptoKey }> {
  const pair = await crypto.subtle.generateKey(
    { name: "RSASSA-PKCS1-v1_5", modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]), hash: "SHA-256" },
    true,
    ["sign", "verify"],
  );
  const der = new Uint8Array(await crypto.subtle.exportKey("pkcs8", pair.privateKey));
  let bin = "";
  for (const b of der) bin += String.fromCharCode(b);
  const pem = `-----BEGIN PRIVATE KEY-----\n${btoa(bin).replace(/(.{64})/g, "$1\n")}\n-----END PRIVATE KEY-----\n`;
  const json = JSON.stringify({ client_email: "push@iamb-test.iam.gserviceaccount.com", private_key: pem, project_id: "iamb-test" });
  return { json, publicKey: pair.publicKey };
}

interface Call {
  url: string;
  headers: Record<string, string>;
  body: string;
}

/** A world of fakes. `takes` are the answers of push_take, in order (then nothing due). */
function world(takes: unknown[], fcm: (token: string) => { status: number; body?: unknown }) {
  const calls: Call[] = [];
  const logs: Record<string, unknown>[] = [];
  const slept: number[] = [];
  let clock = 1_800_000_000_000;
  const tools: Tools = {
    fetch: (async (input: string | URL | Request, init?: RequestInit) => {
      const url = String(input);
      const headers = Object.fromEntries(Object.entries((init?.headers ?? {}) as Record<string, string>));
      const body = String(init?.body ?? "");
      calls.push({ url, headers, body });
      if (url.endsWith("/rest/v1/rpc/push_take")) {
        if (JSON.parse(body).p_secret !== SECRET) return Response.json({ error: "forbidden" });
        return Response.json(takes.shift() ?? { error: null, due: [], next_in: null });
      }
      if (url.endsWith("/rest/v1/rpc/push_forget")) return Response.json({ error: null });
      if (url === "https://oauth2.googleapis.com/token") return Response.json({ access_token: "ya29.test", expires_in: 3600 });
      if (url.startsWith("https://fcm.googleapis.com/")) {
        const r = fcm(JSON.parse(body).message.token);
        return Response.json(r.body ?? {}, { status: r.status });
      }
      return new Response(null, { status: 599 });
    }) as typeof fetch,
    now: () => clock,
    sleep: async (ms: number) => {
      slept.push(ms);
      clock += ms;
    },
    log: (line) => logs.push(line),
  };
  return { calls, logs, slept, tools };
}

function request(secret: string | null, method = "POST"): Request {
  const headers: Record<string, string> = {};
  if (secret !== null) headers["x-iamb-wake"] = secret;
  return new Request("https://example.supabase.co/functions/v1/push-wake", { method, headers, body: method === "POST" ? "{}" : undefined });
}

async function env(): Promise<{ env: Env; publicKey: CryptoKey }> {
  const sa = await serviceAccount();
  return { env: { supabaseUrl: "https://example.supabase.co", serviceKey: "service-key", serviceAccount: sa.json }, publicKey: sa.publicKey };
}

test("sends an empty message to each due device, and forgets an unregistered token", async () => {
  resetForTests();
  const { env: e, publicKey } = await env();
  const w = world(
    [{ error: null, due: [{ device: "d1", token: "tok-one" }, { device: "d2", token: "tok-gone" }], next_in: null }],
    (token) => token === "tok-gone"
      ? { status: 404, body: { error: { status: "NOT_FOUND", details: [{ errorCode: "UNREGISTERED" }] } } }
      : { status: 200, body: { name: "projects/iamb-test/messages/1" } },
  );
  const res = await handle(request(SECRET), e, w.tools);
  assert.equal(res.status, 200);
  assert.deepEqual(await res.json(), { sent: 1, failed: 1 });

  const sends = w.calls.filter((c) => c.url.startsWith("https://fcm.googleapis.com/"));
  assert.equal(sends.length, 2);
  assert.equal(sends[0].url, "https://fcm.googleapis.com/v1/projects/iamb-test/messages:send");
  assert.equal(sends[0].headers["Authorization"], "Bearer ya29.test");
  assert.deepEqual(JSON.parse(sends[0].body), {
    message: { token: "tok-one", data: { sync: "1" }, android: { priority: "HIGH", collapse_key: "sync", ttl: "600s" } },
  });

  const forget = w.calls.filter((c) => c.url.endsWith("/rpc/push_forget"));
  assert.equal(forget.length, 1);
  assert.deepEqual(JSON.parse(forget[0].body), { p_device: "d2", p_token: "tok-gone" });
  for (const c of w.calls.filter((c) => c.url.includes("/rest/v1/"))) {
    assert.equal(c.headers["Content-Profile"], "api_service");
    assert.equal(c.headers["Authorization"], "Bearer service-key");
  }

  // The assertion sent to Google is a JWT signed with the service account's key.
  const token = w.calls.find((c) => c.url === "https://oauth2.googleapis.com/token")!;
  const assertion = new URLSearchParams(token.body).get("assertion")!;
  const [h, p, s] = assertion.split(".");
  const sig = Uint8Array.from(atob(s.replace(/-/g, "+").replace(/_/g, "/")), (ch) => ch.charCodeAt(0));
  assert.ok(await crypto.subtle.verify("RSASSA-PKCS1-v1_5", publicKey, sig, new TextEncoder().encode(`${h}.${p}`)));
  const claims = JSON.parse(atob(p.replace(/-/g, "+").replace(/_/g, "/")));
  assert.equal(claims.scope, "https://www.googleapis.com/auth/firebase.messaging");
  assert.equal(claims.aud, "https://oauth2.googleapis.com/token");
  assert.equal(claims.exp - claims.iat, 3600);

  // The log names devices and status codes, never a token.
  assert.deepEqual(w.logs.filter((l) => l.event === "push").map((l) => [l.device, l.status, l.code]),
                   [["d1", 200, null], ["d2", 404, "UNREGISTERED"]]);
  assert.ok(!JSON.stringify(w.logs).includes("tok-"));
});

test("a wrong or missing secret does nothing", async () => {
  resetForTests();
  const { env: e } = await env();
  const w = world([], () => ({ status: 200 }));
  assert.equal((await handle(request("wrong"), e, w.tools)).status, 403);
  assert.equal((await handle(request(null), e, w.tools)).status, 403);
  assert.equal((await handle(request(SECRET, "GET"), e, w.tools)).status, 405);
  assert.ok(!w.calls.some((c) => !c.url.endsWith("/rpc/push_take")), "only the check was made");
});

test("waits for a device due within 15 seconds, not longer", async () => {
  resetForTests();
  const { env: e } = await env();
  const w = world(
    [
      { error: null, due: [], next_in: 4000 },
      { error: null, due: [{ device: "d1", token: "tok-one" }], next_in: 60_000 },
    ],
    () => ({ status: 200 }),
  );
  const res = await handle(request(SECRET), e, w.tools);
  assert.deepEqual(await res.json(), { sent: 1, failed: 0 });
  assert.deepEqual(w.slept, [4050], "slept once, until the device was due, and not for the one a minute away");
});

test("retries once after a 503 and gives up after a second; a 401 gets a new access token", async () => {
  resetForTests();
  const { env: e } = await env();
  let n = 0;
  const w = world(
    [{ error: null, due: [{ device: "d1", token: "tok-one" }, { device: "d2", token: "tok-two" }], next_in: null }],
    (token) => {
      n++;
      if (token === "tok-one") return { status: 503 };
      return n === 3 ? { status: 401 } : { status: 200 };
    },
  );
  const res = await handle(request(SECRET), e, w.tools);
  assert.deepEqual(await res.json(), { sent: 1, failed: 1 });
  assert.equal(w.calls.filter((c) => c.url === "https://oauth2.googleapis.com/token").length, 2, "a new access token after the 401");
  assert.equal(w.calls.filter((c) => c.url.endsWith("/rpc/push_forget")).length, 0, "nothing forgotten");
});

test("no service account: nothing is sent, and it says so", async () => {
  resetForTests();
  const w = world([{ error: null, due: [{ device: "d1", token: "tok-one" }], next_in: null }], () => ({ status: 200 }));
  const res = await handle(request(SECRET), { supabaseUrl: "https://example.supabase.co", serviceKey: "k", serviceAccount: "" }, w.tools);
  assert.equal(res.status, 500);
  assert.deepEqual(w.logs, [{ event: "push_not_configured", due: 1 }]);
});

test("base64url has no padding or + /", () => {
  assert.equal(base64url(new Uint8Array([0xfb, 0xff, 0xfe])), "-__-");
  assert.equal(base64url("a"), "YQ");
});
