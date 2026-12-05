import { type FormEvent, useEffect, useId, useState } from "react";

import { ConfirmDialog } from "../Dialogs";
import { ACCOUNT_COPY, type AccountApi, type AccountView, accountProblem, failureCode } from "./account";
import type { SectionProps } from "./section";

/**
 * Account (ADR-0020, ADR-0029): signing this computer in to sync, by a link sent to an email
 * address, and out. It talks to the sync agent, not the service, so it works whether or not the
 * service answers.
 */
export function AccountSection({ env, mac }: SectionProps) {
  const api = env.settings?.account;
  if (!api) return <p className="help">{ACCOUNT_COPY.unavailable}</p>;
  return <AccountBody api={api} mac={mac} />;
}

function formatTime(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

function AccountBody({ api, mac }: { api: AccountApi; mac: boolean }) {
  const [view, setView] = useState<AccountView | null>(null);
  const [email, setEmail] = useState("");
  const [busy, setBusy] = useState<"sign_in" | "sync" | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const emailId = useId();

  useEffect(() => {
    let live = true;
    // The agent's newest word replaces an older problem of this window's.
    const stop = api.onChange((v) => {
      if (!live) return;
      setView(v);
      setProblem(null);
    });
    api.status().then(
      (v) => live && setView(v),
      () => live && setView({ state: "unavailable", email: null, lastSync: null, error: null }),
    );
    return () => {
      live = false;
      stop();
    };
  }, [api]);

  const run = (what: "sign_in" | "sync" | null, call: () => Promise<AccountView>) => {
    setProblem(null);
    setBusy(what);
    call().then(
      (v) => {
        setView(v);
        setBusy(null);
      },
      (e: unknown) => {
        setProblem(accountProblem(failureCode(e)));
        setBusy(null);
      },
    );
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const typed = email.trim();
    if (typed === "") return;
    run("sign_in", () => api.signIn(typed));
  };

  if (view === null) return <p className="help">Reading the account…</p>;

  const shown = problem ?? accountProblem(view.error, view.state === "signed_in");

  return (
    <div className="st-account">
      {view.state === "unavailable" && <p className="help">{ACCOUNT_COPY.unavailable}</p>}

      {view.state === "signed_out" && (
        <>
          <p>{ACCOUNT_COPY.intro}</p>
          <p className="help st-account-privacy">{ACCOUNT_COPY.privacy}</p>
          <form className="st-account-form" onSubmit={submit}>
            <label className="label" htmlFor={emailId}>
              {ACCOUNT_COPY.email}
            </label>
            <input
              id={emailId}
              className="input"
              type="email"
              autoComplete="email"
              spellCheck={false}
              value={email}
              onChange={(e) => setEmail(e.target.value)}
              aria-describedby={`${emailId}-help`}
            />
            <span className="help" id={`${emailId}-help`}>
              {ACCOUNT_COPY.emailHelp}
            </span>
            <div>
              <button type="submit" className="button primary" disabled={busy !== null || email.trim() === ""}>
                {busy === "sign_in" ? ACCOUNT_COPY.sending : ACCOUNT_COPY.signIn}
              </button>
            </div>
          </form>
        </>
      )}

      {view.state === "signing_in" && (
        <div className="st-account-waiting" role="status">
          <p className="label">{ACCOUNT_COPY.waitingTitle}</p>
          <p>{ACCOUNT_COPY.waiting(view.email ?? "your address")}</p>
          <button type="button" className="button" onClick={() => run(null, api.cancelSignIn)}>
            {ACCOUNT_COPY.cancel}
          </button>
        </div>
      )}

      {view.state === "signed_in" && (
        <>
          <dl className="st-about">
            <div>
              <dt>{ACCOUNT_COPY.signedInAs}</dt>
              <dd>{view.email ?? "—"}</dd>
            </div>
            <div>
              <dt>{ACCOUNT_COPY.lastSync}</dt>
              <dd>{view.lastSync === null ? ACCOUNT_COPY.never : formatTime(view.lastSync)}</dd>
            </div>
          </dl>
          <div className="st-about-actions">
            <button type="button" className="button" disabled={busy !== null} onClick={() => run("sync", api.syncNow)}>
              {busy === "sync" ? ACCOUNT_COPY.syncing : ACCOUNT_COPY.syncNow}
            </button>
            <button type="button" className="button" onClick={() => setAsking(true)}>
              {ACCOUNT_COPY.signOut}
            </button>
          </div>
        </>
      )}

      {shown && (
        <p className="field-message error" role="alert">
          {shown}
        </p>
      )}

      {asking && (
        <ConfirmDialog
          title={ACCOUNT_COPY.signOutTitle}
          body={ACCOUNT_COPY.signOutBody}
          confirm={ACCOUNT_COPY.signOutConfirm}
          mac={mac}
          onCancel={() => setAsking(false)}
          onConfirm={() => {
            setAsking(false);
            run(null, api.signOut);
          }}
        />
      )}
    </div>
  );
}
