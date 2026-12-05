// The edge function `push-wake` on Supabase (Deno). The work is in `wake.ts`.
//
// Deploy without JWT verification (the database calls it with a secret header, not a user's token):
//   supabase functions deploy push-wake --no-verify-jwt
// Secret: FIREBASE_SERVICE_ACCOUNT (the Firebase service account's JSON key). SUPABASE_URL and
// SUPABASE_SERVICE_ROLE_KEY are set by the platform.

import { handle } from "./wake.ts";

Deno.serve((req: Request) =>
  handle(
    req,
    {
      supabaseUrl: Deno.env.get("SUPABASE_URL") ?? "",
      serviceKey: Deno.env.get("SUPABASE_SERVICE_ROLE_KEY") ?? "",
      serviceAccount: Deno.env.get("FIREBASE_SERVICE_ACCOUNT") ?? "",
    },
    {
      fetch,
      now: () => Date.now(),
      sleep: (ms: number) => new Promise((r) => setTimeout(r, ms)),
      log: (line: Record<string, unknown>) => console.log(JSON.stringify(line)),
    },
  )
);
