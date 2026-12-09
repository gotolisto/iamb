import { useCallback, useEffect, useId, useState } from "react";

import type { PasswordEntry } from "../api";
import { isCommandError } from "../../ipc";
import { Dialog } from "../Dialog";
import { Buttons, ConfirmDialog } from "../Dialogs";
import type { SectionProps } from "./section";

/** The words of the Passwords section (ADR-0032). */
export const PASSWORD_COPY = {
  intro:
    "Give a password an abbreviation, such as ;bank. Click into a password field, type the abbreviation and a space: lambexpand removes it and types the password, key by key, never through the clipboard. You can also find a password by its name in search.",
  why: "Snippets never expand in password fields; passwords saved here do. Only their abbreviations are recognised there.",
  where:
    "Each password is kept in your system’s password store (Credential Manager on Windows, the Keychain on macOS), not in your library. It is never synced, exported or shown, and lambexpand cannot show it to you again.",
  web: "lambexpand cannot tell which website a browser shows, so it cannot warn you about a fake sign-in page. For websites, a password manager is safer.",
  empty: "No passwords yet.",
  add: "Add password…",
  change: "Change…",
  remove: "Remove…",
  anyField: "Any field",
  anyFieldHelp:
    "Also type it into fields lambexpand does not recognise as password fields, such as a password prompt in a terminal. Off: password fields only.",
  passwordsOnly: "Password fields only",
  anywhere: "Any field",
  newTitle: "Add a password",
  editTitle: (label: string) => `Change “${label}”`,
  name: "Name",
  namePlaceholder: "For example: Bank sign-in",
  abbreviation: "Abbreviation",
  abbreviationPlaceholder: "For example: ;bank",
  abbreviationHelp:
    "Type it in a password field, then a space, to have the password typed. Start it with a sign such as ; so that a password you type yourself does not set it off.",
  noAbbreviation: "no abbreviation",
  conflict: "Another password has this abbreviation.",
  value: "Password",
  valueKeep: "Leave empty to keep the saved password.",
  show: "Show",
  hide: "Hide",
  save: "Save",
  cancel: "Cancel",
  removeTitle: (label: string) => `Remove “${label}”?`,
  removeBody: "lambexpand removes the password from your system’s password store. This cannot be undone.",
  removeConfirm: "Remove password",
  failed: "lambexpand could not do that. Try again.",
} as const;

function failureText(e: unknown): string {
  if (isCommandError(e) && e.code === "conflict") return PASSWORD_COPY.conflict;
  return isCommandError(e) && e.code === "invalid" && e.message ? e.message : PASSWORD_COPY.failed;
}

/** Passwords: the list, and adding, changing and removing one. */
export function PasswordsSection({ env, mac, offline }: SectionProps) {
  const api = env.api;
  const [list, setList] = useState<PasswordEntry[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState<PasswordEntry | "new" | null>(null);
  const [removing, setRemoving] = useState<PasswordEntry | null>(null);

  const reload = useCallback(() => {
    api.listPasswords().then(
      (l) => {
        setList(l);
        setError(null);
      },
      (e: unknown) => setError(failureText(e)),
    );
  }, [api]);
  useEffect(reload, [reload]);

  return (
    <>
      <p className="help">{PASSWORD_COPY.intro}</p>
      <p className="help">{PASSWORD_COPY.why}</p>
      <p className="help">{PASSWORD_COPY.where}</p>
      <p className="help">{PASSWORD_COPY.web}</p>
      {error && (
        <p className="field-message error" role="alert">
          {error}
        </p>
      )}
      <div className="st-row">
        <div className="st-control">
          <button type="button" className="button" disabled={offline} onClick={() => setEditing("new")}>
            {PASSWORD_COPY.add}
          </button>
        </div>
      </div>
      {list !== null && list.length === 0 && <p className="help">{PASSWORD_COPY.empty}</p>}
      {list !== null && list.length > 0 && (
        <ul className="st-passwords" aria-label="Passwords">
          {list.map((p) => (
            <li key={p.id} className="st-row">
              <div className="st-text">
                <span className="label">{p.label}</span>
                <span className="help">
                  {p.abbreviation ? <code>{p.abbreviation}</code> : PASSWORD_COPY.noAbbreviation} · •••••••• ·{" "}
                  {p.anyField ? PASSWORD_COPY.anywhere : PASSWORD_COPY.passwordsOnly}
                </span>
              </div>
              <div className="st-control">
                <button
                  type="button"
                  className="button"
                  disabled={offline}
                  aria-label={`${PASSWORD_COPY.change} ${p.label}`}
                  onClick={() => setEditing(p)}
                >
                  {PASSWORD_COPY.change}
                </button>
                <button
                  type="button"
                  className="button"
                  disabled={offline}
                  aria-label={`${PASSWORD_COPY.remove} ${p.label}`}
                  onClick={() => setRemoving(p)}
                >
                  {PASSWORD_COPY.remove}
                </button>
              </div>
            </li>
          ))}
        </ul>
      )}
      {editing !== null && (
        <PasswordDialog
          entry={editing === "new" ? null : editing}
          mac={mac}
          onCancel={() => setEditing(null)}
          onSave={async (draft) => {
            await api.savePassword(draft);
            setEditing(null);
            reload();
          }}
        />
      )}
      {removing && (
        <ConfirmDialog
          title={PASSWORD_COPY.removeTitle(removing.label)}
          body={PASSWORD_COPY.removeBody}
          confirm={PASSWORD_COPY.removeConfirm}
          mac={mac}
          onCancel={() => setRemoving(null)}
          onConfirm={() => {
            const id = removing.id;
            setRemoving(null);
            api.deletePassword(id).then(reload, (e: unknown) => setError(failureText(e)));
          }}
        />
      )}
    </>
  );
}

function PasswordDialog({
  entry,
  mac,
  onCancel,
  onSave,
}: {
  entry: PasswordEntry | null;
  mac: boolean;
  onCancel: () => void;
  onSave: (draft: {
    id?: string;
    label: string;
    abbreviation: string;
    anyField: boolean;
    value?: string;
  }) => Promise<void>;
}) {
  const id = useId();
  const [label, setLabel] = useState(entry?.label ?? "");
  const [abbreviation, setAbbreviation] = useState(entry?.abbreviation ?? "");
  const [value, setValue] = useState("");
  const [anyField, setAnyField] = useState(entry?.anyField ?? false);
  const [shown, setShown] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const canSave = label.trim() !== "" && (entry !== null || value !== "") && !busy;

  const save = () => {
    if (!canSave) return;
    setBusy(true);
    onSave({
      ...(entry ? { id: entry.id } : {}),
      label: label.trim(),
      abbreviation: abbreviation.trim(),
      anyField,
      ...(value !== "" ? { value } : {}),
    }).then(
      () => setValue(""),
      (e: unknown) => {
        setBusy(false);
        setError(failureText(e));
      },
    );
  };

  return (
    <Dialog
      title={entry ? PASSWORD_COPY.editTitle(entry.label) : PASSWORD_COPY.newTitle}
      onCancel={onCancel}
      actions={
        <Buttons
          mac={mac}
          primary={
            <button type="button" className="button primary" disabled={!canSave} onClick={save}>
              {PASSWORD_COPY.save}
            </button>
          }
          cancel={
            <button type="button" className="button" onClick={onCancel}>
              {PASSWORD_COPY.cancel}
            </button>
          }
        />
      }
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          save();
        }}
      >
        <label className="label" htmlFor={`${id}-name`}>
          {PASSWORD_COPY.name}
        </label>
        <input
          id={`${id}-name`}
          className="input"
          data-autofocus=""
          maxLength={100}
          placeholder={PASSWORD_COPY.namePlaceholder}
          value={label}
          onChange={(e) => setLabel(e.target.value)}
        />
        <label className="label" htmlFor={`${id}-abbr`}>
          {PASSWORD_COPY.abbreviation}
        </label>
        <input
          id={`${id}-abbr`}
          className="input"
          maxLength={64}
          spellCheck={false}
          autoComplete="off"
          placeholder={PASSWORD_COPY.abbreviationPlaceholder}
          aria-describedby={`${id}-abbr-help`}
          value={abbreviation}
          onChange={(e) => setAbbreviation(e.target.value)}
        />
        <span className="help" id={`${id}-abbr-help`}>
          {PASSWORD_COPY.abbreviationHelp}
        </span>
        <label className="label" htmlFor={`${id}-value`}>
          {PASSWORD_COPY.value}
        </label>
        <span className="st-password-input">
          <input
            id={`${id}-value`}
            className="input"
            type={shown ? "text" : "password"}
            autoComplete="new-password"
            spellCheck={false}
            maxLength={256}
            aria-describedby={entry ? `${id}-keep` : undefined}
            value={value}
            onChange={(e) => setValue(e.target.value)}
          />
          <button type="button" className="button" aria-pressed={shown} onClick={() => setShown((s) => !s)}>
            {shown ? PASSWORD_COPY.hide : PASSWORD_COPY.show}
          </button>
        </span>
        {entry && (
          <span className="help" id={`${id}-keep`}>
            {PASSWORD_COPY.valueKeep}
          </span>
        )}
        <label className="st-check">
          <input type="checkbox" checked={anyField} onChange={(e) => setAnyField(e.target.checked)} />
          <span>
            <span className="label">{PASSWORD_COPY.anyField}</span>
            <span className="help">{PASSWORD_COPY.anyFieldHelp}</span>
          </span>
        </label>
        {error && (
          <p className="field-message error" role="alert">
            {error}
          </p>
        )}
      </form>
    </Dialog>
  );
}
