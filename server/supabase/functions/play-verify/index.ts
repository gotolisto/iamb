// The edge function `play-verify` on Supabase (Deno). The work is in `verify.ts`.
//
// Deploy without the platform's JWT check: a phone's call carries the user's access token, which
// the function checks with the authentication service itself; the database's hourly call carries a
// secret header instead.
//   supabase functions deploy play-verify --no-verify-jwt
// Secrets: GOOGLE_PLAY_SERVICE_ACCOUNT (the JSON key of a service account that Play Console allows
// to view financial data), IAMB_ANDROID_PACKAGE (optional; com.gotolisto.iamb). SUPABASE_URL,
// SUPABASE_ANON_KEY and SUPABASE_SERVICE_ROLE_KEY are set by the platform.

import { handle } from "./verify.ts";

Deno.serve((req: Request) =>
  handle(
    req,
    {
      supabaseUrl: Deno.env.get("SUPABASE_URL") ?? "",
      publicKey: Deno.env.get("SUPABASE_ANON_KEY") ?? "",
      serviceKey: Deno.env.get("SUPABASE_SERVICE_ROLE_KEY") ?? "",
      serviceAccount: Deno.env.get("GOOGLE_PLAY_SERVICE_ACCOUNT") ?? "",
      packageName: Deno.env.get("IAMB_ANDROID_PACKAGE") || "com.gotolisto.iamb",
    },
    {
      fetch,
      now: () => Date.now(),
      log: (line: Record<string, unknown>) => console.log(JSON.stringify(line)),
    },
  )
);
