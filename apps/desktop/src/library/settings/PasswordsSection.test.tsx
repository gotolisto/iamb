// @vitest-environment jsdom
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { PASSWORD_COPY } from "./PasswordsSection";
import { SettingsView } from "./SettingsView";
import { type Rig, rig } from "./testkit";

async function open(r: Rig) {
  const user = userEvent.setup();
  render(<SettingsView env={r.env} />);
  await screen.findByRole("heading", { name: "General" });
  await user.click(screen.getByRole("button", { name: "Passwords" }));
  await screen.findByText(PASSWORD_COPY.empty);
  return user;
}

describe("Passwords (ADR-0032)", () => {
  it("adds a password whose value is never shown again", async () => {
    const r = rig();
    const user = await open(r);
    await user.click(screen.getByRole("button", { name: PASSWORD_COPY.add }));
    const dialog = screen.getByRole("dialog", { name: PASSWORD_COPY.newTitle });
    const save = within(dialog).getByRole("button", { name: PASSWORD_COPY.save });
    expect((save as HTMLButtonElement).disabled).toBe(true);
    await user.type(within(dialog).getByLabelText(PASSWORD_COPY.name), "Bank");
    await user.type(within(dialog).getByLabelText(PASSWORD_COPY.abbreviation), ";bank");
    const value = within(dialog).getByLabelText(PASSWORD_COPY.value);
    expect(value.getAttribute("type")).toBe("password");
    await user.type(value, "hunter2");
    await user.click(save);

    const list = await screen.findByRole("list", { name: "Passwords" });
    expect(within(list).getByText("Bank")).toBeTruthy();
    expect(within(list).getByText(/Password fields only/)).toBeTruthy();
    expect(within(list).getByText(";bank")).toBeTruthy();
    expect(document.body.textContent).not.toContain("hunter2");
    expect(r.library.calls).toContain("savePassword");
  });

  it("changes a password's setting and keeps its value when none is typed", async () => {
    const r = rig();
    await r.env.api.savePassword({ label: "Mail", abbreviation: "", anyField: false, value: "secret" });
    const user = userEvent.setup();
    render(<SettingsView env={r.env} />);
    await screen.findByRole("heading", { name: "General" });
    await user.click(screen.getByRole("button", { name: "Passwords" }));
    await user.click(await screen.findByRole("button", { name: `${PASSWORD_COPY.change} Mail` }));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByText(PASSWORD_COPY.valueKeep)).toBeTruthy();
    await user.click(within(dialog).getByRole("checkbox", { name: /Any field/ }));
    await user.click(within(dialog).getByRole("button", { name: PASSWORD_COPY.save }));
    await waitFor(() => expect(screen.getByText(/· Any field/)).toBeTruthy());
    const [saved] = await r.env.api.listPasswords();
    expect(saved?.anyField).toBe(true);
  });

  it("says why a value is refused and keeps the dialog open", async () => {
    const r = rig();
    const user = await open(r);
    await user.click(screen.getByRole("button", { name: PASSWORD_COPY.add }));
    const dialog = screen.getByRole("dialog");
    await user.type(within(dialog).getByLabelText(PASSWORD_COPY.name), "Bank");
    await user.type(within(dialog).getByLabelText(PASSWORD_COPY.value), "a\tb");
    await user.click(within(dialog).getByRole("button", { name: PASSWORD_COPY.save }));
    expect((await within(dialog).findByRole("alert")).textContent).toMatch(/control character/);
  });

  it("removes a password after asking", async () => {
    const r = rig();
    await r.env.api.savePassword({ label: "Old", abbreviation: "", anyField: false, value: "x" });
    const user = userEvent.setup();
    render(<SettingsView env={r.env} />);
    await screen.findByRole("heading", { name: "General" });
    await user.click(screen.getByRole("button", { name: "Passwords" }));
    await user.click(await screen.findByRole("button", { name: `${PASSWORD_COPY.remove} Old` }));
    await user.click(screen.getByRole("button", { name: PASSWORD_COPY.removeConfirm }));
    expect(await screen.findByText(PASSWORD_COPY.empty)).toBeTruthy();
    expect(r.library.calls).toContain("deletePassword");
  });

  it("refuses an abbreviation another password has", async () => {
    const r = rig();
    await r.env.api.savePassword({ label: "Bank", abbreviation: ";bank", anyField: false, value: "a" });
    const user = userEvent.setup();
    render(<SettingsView env={r.env} />);
    await screen.findByRole("heading", { name: "General" });
    await user.click(screen.getByRole("button", { name: "Passwords" }));
    await user.click(await screen.findByRole("button", { name: PASSWORD_COPY.add }));
    const dialog = screen.getByRole("dialog");
    await user.type(within(dialog).getByLabelText(PASSWORD_COPY.name), "Other");
    await user.type(within(dialog).getByLabelText(PASSWORD_COPY.abbreviation), ";BANK");
    await user.type(within(dialog).getByLabelText(PASSWORD_COPY.value), "b");
    await user.click(within(dialog).getByRole("button", { name: PASSWORD_COPY.save }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe(PASSWORD_COPY.conflict);
  });
});
