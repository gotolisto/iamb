// @vitest-environment jsdom
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { act } from "react";
import { describe, expect, it } from "vitest";

import { Failure } from "../testkit";
import {
  ACCOUNT_COPY,
  type AccountApi,
  type AccountView,
  accountProblem,
  createAccountApi,
  failureCode,
  isAccountView,
} from "./account";
import { PRIVACY_STATEMENTS } from "./PrivacySection";
import { SettingsView } from "./SettingsView";
import { createFakeSettings, rig } from "./testkit";

const signedOut: AccountView = { state: "signed_out", email: null, lastSync: null, error: null };

/** A sync agent over memory: answers as `iamb-sync` does, and pushes changes when told. */
function fakeAccount(initial: AccountView = signedOut) {
  let view = initial;
  let refuse: string | null = null;
  const calls: string[] = [];
  const listeners = new Set<(v: AccountView) => void>();
  const api: AccountApi = {
    status: async () => view,
    signIn: async (email) => {
      calls.push(`signIn ${email}`);
      if (refuse) throw new Failure("unavailable", refuse);
      view = { state: "signing_in", email, lastSync: null, error: null };
      return view;
    },
    cancelSignIn: async () => {
      calls.push("cancelSignIn");
      view = signedOut;
      return view;
    },
    signOut: async () => {
      calls.push("signOut");
      view = signedOut;
      return view;
    },
    syncNow: async () => {
      calls.push("syncNow");
      return view;
    },
    onChange: (handler) => {
      listeners.add(handler);
      return () => listeners.delete(handler);
    },
  };
  return {
    api,
    calls,
    refuse: (code: string | null) => {
      refuse = code;
    },
    emit: (next: AccountView) => {
      view = next;
      act(() => {
        for (const l of [...listeners]) l(next);
      });
    },
  };
}

async function open(account: ReturnType<typeof fakeAccount>) {
  const r = rig({}, { settings: { ...createFakeSettings().api, account: account.api } });
  const user = userEvent.setup();
  render(<SettingsView env={r.env} />);
  await screen.findByRole("heading", { name: "General" });
  await user.click(screen.getByRole("button", { name: "Account" }));
  await screen.findByRole("heading", { name: "Account" });
  return user;
}

describe("Account (ADR-0020, ADR-0029)", () => {
  it("signs in by an emailed link, syncs and signs out", async () => {
    const account = fakeAccount();
    const user = await open(account);
    // Before signing in, it says the snippets go to the server and who can read them.
    expect(await screen.findByText(ACCOUNT_COPY.privacy)).toBeTruthy();
    const send = screen.getByRole("button", { name: ACCOUNT_COPY.signIn }) as HTMLButtonElement;
    expect(send.disabled).toBe(true);
    await user.type(screen.getByLabelText(ACCOUNT_COPY.email), " ana@example.com ");
    await user.click(send);
    expect(account.calls).toContain("signIn ana@example.com");
    expect(await screen.findByText(ACCOUNT_COPY.waiting("ana@example.com"))).toBeTruthy();

    // The link was opened in the browser: the agent says so.
    account.emit({ state: "signed_in", email: "ana@example.com", lastSync: null, error: null });
    expect(await screen.findByText("ana@example.com")).toBeTruthy();
    expect(screen.getByText(ACCOUNT_COPY.never)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: ACCOUNT_COPY.syncNow }));
    expect(account.calls).toContain("syncNow");

    await user.click(screen.getByRole("button", { name: ACCOUNT_COPY.signOut }));
    const dialog = screen.getByRole("alertdialog");
    expect(within(dialog).getByText(ACCOUNT_COPY.signOutBody)).toBeTruthy();
    await user.click(within(dialog).getByRole("button", { name: ACCOUNT_COPY.signOutConfirm }));
    expect(account.calls).toContain("signOut");
    expect(await screen.findByLabelText(ACCOUNT_COPY.email)).toBeTruthy();
  });

  it("can stop waiting for the link", async () => {
    const account = fakeAccount({ state: "signing_in", email: "ana@example.com", lastSync: null, error: null });
    const user = await open(account);
    await user.click(await screen.findByRole("button", { name: ACCOUNT_COPY.cancel }));
    expect(account.calls).toEqual(["cancelSignIn"]);
    expect(await screen.findByRole("button", { name: ACCOUNT_COPY.signIn })).toBeTruthy();
  });

  it("says why a sign-in did not start or did not finish", async () => {
    const account = fakeAccount();
    account.refuse("rate_limited");
    const user = await open(account);
    await user.type(await screen.findByLabelText(ACCOUNT_COPY.email), "ana@example.com");
    await user.click(screen.getByRole("button", { name: ACCOUNT_COPY.signIn }));
    expect((await screen.findByRole("alert")).textContent).toBe(accountProblem("rate_limited"));

    // Later the agent reports a link that came back refused: that is what shows now.
    account.emit({ state: "signed_out", email: null, lastSync: null, error: "link_refused" });
    await waitFor(() => expect(screen.getByRole("alert").textContent).toBe(accountProblem("link_refused")));
  });

  it("shows the agent's last error, worded for a sync round when signed in", async () => {
    const account = fakeAccount({ state: "signed_in", email: "ana@example.com", lastSync: 1, error: "rate_limited" });
    await open(account);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe(accountProblem("rate_limited", true));
    expect(alert.textContent).not.toContain("sign-in emails");
  });

  it("is unavailable without a sync agent", async () => {
    await open(fakeAccount({ state: "unavailable", email: null, lastSync: null, error: null }));
    expect(await screen.findByText(ACCOUNT_COPY.unavailable)).toBeTruthy();
    expect(screen.queryByLabelText(ACCOUNT_COPY.email)).toBeNull();
  });

  it("is named in the privacy statements", () => {
    expect(PRIVACY_STATEMENTS.some((s) => s.includes("sync server"))).toBe(true);
  });
});

describe("the account's commands", () => {
  it("checks what comes back and hears changes", async () => {
    const sent: { command: string; args?: Record<string, unknown> | undefined }[] = [];
    const hub: { push: ((payload: unknown) => void) | null } = { push: null };
    const api = createAccountApi(
      async <T,>(command: string, args?: Record<string, unknown>) => {
        sent.push({ command, args });
        return (command === "account_status" ? { nope: 1 } : signedOut) as T;
      },
      (handler) => {
        hub.push = handler;
        return () => {
          hub.push = null;
        };
      },
    );
    await expect(api.status()).rejects.toMatchObject({ code: "unexpected_response" });
    await api.signIn("ana@example.com");
    expect(sent.at(-1)).toEqual({ command: "account_sign_in", args: { email: "ana@example.com" } });
    await api.cancelSignIn();
    await api.signOut();
    await api.syncNow();
    expect(sent.map((s) => s.command)).toEqual([
      "account_status",
      "account_sign_in",
      "account_cancel_sign_in",
      "account_sign_out",
      "account_sync_now",
    ]);
    const heard: AccountView[] = [];
    const stop = api.onChange((v) => heard.push(v));
    hub.push?.({ state: "nonsense" });
    hub.push?.(signedOut);
    expect(heard).toEqual([signedOut]);
    stop();
    expect(hub.push).toBeNull();
  });

  it("reads the agent's code from a refusal", () => {
    expect(failureCode(new Failure("unavailable", "rate_limited"))).toBe("rate_limited");
    expect(failureCode(new Failure("disconnected", "the connection ended"))).toBe("sync_unavailable");
    expect(failureCode(new Failure("internal", "x"))).toBe("internal");
    expect(failureCode("?")).toBe("unknown");
    expect(isAccountView({ state: "signed_in", email: "a@b.c", lastSync: 3, error: null })).toBe(true);
    expect(isAccountView({ state: "signed_in", email: 3, lastSync: null, error: null })).toBe(false);
  });
});
