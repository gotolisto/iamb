// Settings → Account: the typed commands over the `account_*` Tauri commands of
// src-tauri/src/app/account_commands.rs, the `iamb:account` event, and the words for each
// state and error code (ADR-0020, ADR-0029).
//
// `AccountView` mirrors src-tauri/src/account.rs by hand; `isAccountView` checks what comes back.
// Nothing here logs: the sign-in carries the address the user typed.

import { listen } from "@tauri-apps/api/event";

import { type CommandName, type Invoke, invoke } from "../../ipc";

/** The Tauri event that carries an `AccountView`. */
export const ACCOUNT_EVENT = "iamb:account";

export type AccountState = "unavailable" | "signed_out" | "signing_in" | "signed_in";

export interface AccountView {
  state: AccountState;
  /** The address signed in, or the one a link was sent to. */
  email: string | null;
  /** The last completed sync, milliseconds since the epoch. */
  lastSync: number | null;
  /** The last error's code. */
  error: string | null;
}

const STATES: readonly string[] = ["unavailable", "signed_out", "signing_in", "signed_in"];
const isStrOrNull = (v: unknown): v is string | null => v === null || typeof v === "string";

export function isAccountView(v: unknown): v is AccountView {
  if (typeof v !== "object" || v === null) return false;
  const a = v as Record<string, unknown>;
  return (
    typeof a.state === "string" &&
    STATES.includes(a.state) &&
    isStrOrNull(a.email) &&
    (a.lastSync === null || typeof a.lastSync === "number") &&
    isStrOrNull(a.error)
  );
}

export interface AccountApi {
  /** The account as last heard (`unavailable` while no sync agent answers). */
  status: () => Promise<AccountView>;
  /** Emails a sign-in link to `email`. */
  signIn: (email: string) => Promise<AccountView>;
  /** Stops waiting for the link. */
  cancelSignIn: () => Promise<AccountView>;
  /** Signs this computer out; the library stays. */
  signOut: () => Promise<AccountView>;
  /** Syncs now. */
  syncNow: () => Promise<AccountView>;
  /** Calls `handler` with each change until the returned function is called. */
  onChange: (handler: (view: AccountView) => void) => () => void;
}

type Listen = (handler: (payload: unknown) => void) => () => void;

/** The commands, over `invoke` and an event subscription (Tauri's, or fakes in tests). */
export function createAccountApi(call: Invoke, subscribe: Listen): AccountApi {
  const checked = async (command: CommandName, args?: Record<string, unknown>) => {
    const view = await call<unknown>(command, args);
    if (!isAccountView(view)) throw { code: "unexpected_response", message: "not an account view" };
    return view;
  };
  return {
    status: () => checked("account_status"),
    signIn: (email) => checked("account_sign_in", { email }),
    cancelSignIn: () => checked("account_cancel_sign_in"),
    signOut: () => checked("account_sign_out"),
    syncNow: () => checked("account_sync_now"),
    onChange: (handler) =>
      subscribe((payload) => {
        if (isAccountView(payload)) handler(payload);
      }),
  };
}

const tauriListen: Listen = (handler) => {
  let stop: (() => void) | null = null;
  let stopped = false;
  void listen<unknown>(ACCOUNT_EVENT, (e) => handler(e.payload)).then((un) => {
    if (stopped) un();
    else stop = un;
  });
  return () => {
    stopped = true;
    stop?.();
  };
};

/** The commands of the running app. */
export const accountApi: AccountApi = createAccountApi(invoke, tauriListen);

/** The words of Settings → Account. */
export const ACCOUNT_COPY = {
  intro: "Sign in to have the same snippets on your other computers and on your phone.",
  privacy:
    "Signing in stores all the snippets on this computer on lambexpand’s sync server. They are encrypted on the way and on disk, but the server and the people who run it can read them. What you type, fill-in values and your clipboard are never sent.",
  email: "Email address",
  emailHelp: "lambexpand emails you a link. Open it on this computer to finish signing in. No password is needed.",
  signIn: "Email me a sign-in link",
  sending: "Sending…",
  waitingTitle: "Check your email",
  waiting: (email: string) =>
    `A sign-in link is on its way to ${email}. Open it on this computer, in any browser, within 15 minutes.`,
  cancel: "Cancel",
  signedInAs: "Signed in as",
  lastSync: "Last synced",
  never: "Not yet",
  syncNow: "Sync now",
  syncing: "Syncing…",
  signOut: "Sign out…",
  signOutTitle: "Sign out of sync?",
  signOutBody:
    "This computer stops syncing. Your snippets stay on this computer, and on the server for your other devices. Snippets from folders others shared with you are removed from this computer.",
  signOutConfirm: "Sign out",
  unavailable: "Sync is not available. The sync helper is not running on this computer.",
  signedInDone: "Signed in. Your snippets are syncing.",
} as const;

/** What an error code means, in a sentence. `syncing`: the code is of a sync round (signed in). */
export function accountProblem(code: string | null | undefined, syncing = false): string | null {
  if (syncing && code === "rate_limited") return "The sync server asked lambexpand to wait. It will try again shortly.";
  if (syncing && code === "network") return "lambexpand could not reach the sync server. It will try again.";
  switch (code) {
    case null:
    case undefined:
    case "":
      return null;
    case "invalid_email":
      return "That doesn’t look like an email address.";
    case "rate_limited":
      return "Too many sign-in emails were sent. Wait a few minutes and try again.";
    case "refused":
      return "The sync server refused this address.";
    case "network":
      return "lambexpand could not reach the sync server. Check your connection and try again.";
    case "link_refused":
      return "That link didn’t sign you in. It may have expired or been used already. Ask for a new one.";
    case "code_refused":
      return "The sign-in could not be finished. Ask for a new link and open it on this computer.";
    case "expired":
      return "The sign-in link was not opened within 15 minutes. Ask for a new one.";
    case "session_ended":
      return "You were signed out by the sync server. Sign in again to keep syncing.";
    case "failed":
      return "The last sync failed. lambexpand will try again.";
    case "stopped":
      return "Syncing stopped because of a problem with the server’s data. lambexpand will try again later.";
    case "token_store":
      return "lambexpand could not save the sign-in in the system’s keychain.";
    case "sync_unavailable":
      return ACCOUNT_COPY.unavailable;
    case "signed_in":
      return "This computer is signed in already.";
    case "signed_out":
      return "This computer is not signed in.";
    default:
      return "Something went wrong. Try again.";
  }
}

/** The codes the sync agent answers with, in the message of a refused command. */
const AGENT_CODES = new Set([
  "invalid_email",
  "rate_limited",
  "refused",
  "network",
  "token_store",
  "sync_unavailable",
  "signed_in",
  "signed_out",
]);

/** The code inside a failed command: the agent's short code is its message. */
export function failureCode(e: unknown): string {
  if (typeof e === "object" && e !== null) {
    const f = e as { code?: unknown; message?: unknown };
    if (typeof f.message === "string" && AGENT_CODES.has(f.message)) return f.message;
    if (f.code === "disconnected" || f.code === "timeout") return "sync_unavailable";
    if (typeof f.code === "string") return f.code;
  }
  return "unknown";
}
