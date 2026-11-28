# Passwords

Iamb can keep passwords and type them into password fields for you: the boxes that show dots or
asterisks instead of what you type. You pick the password in search; Iamb types it key by key.

On macOS, Iamb keeps passwords but does not type them yet: macOS hides typing tools from password
fields in a way Iamb cannot work with safely today.

## Add a password

1. Open **Settings** and choose **Passwords**.
2. Click **Add password…**.
3. Give it a **Name** you will search for, for example **Bank sign-in**.
4. Type the **Password**. **Show** lets you check what you typed.
5. Leave **Any field** off unless you need it (see below), then click **Save**.

The list shows each password's name and dots. Iamb never shows a saved password again. To change
it, click **Change…** and type a new one; leave the box empty to keep the saved one.

A password has at most 256 characters and cannot contain a line break or a tab.

## Type a password

1. Click into the password field of the app or the web page.
2. Open search with your search shortcut.
3. Type part of the password's name. Passwords show a lock and the words "Password · typed as keys
   into a password field".
4. Press **Enter**.

Iamb types the password where the cursor was. It never puts it on the clipboard.

A password is never typed from an abbreviation, and Iamb never types a snippet into a password
field: only passwords go there.

## Fields Iamb does not recognise as password fields

Iamb types a password only into a field the app reports as a password field. Some password
prompts do not say what they are, for example `ssh`, `sudo` or `runas` in a terminal, or a box a
web page draws itself. For those, turn on **Any field** for that password. Iamb then also types
it into ordinary fields, so take care that the cursor is in the right place: in a chat, the
password would be sent as a message.

If Iamb refuses, it shows a short notice and types nothing:

| Notice | What to do |
| --- | --- |
| The cursor is not in a password field | Click into the password field, or turn on **Any field** for the password. |
| You excluded this app | Remove the app from **Settings › Apps**. |
| Iamb cannot see into this window | The app may be running as administrator. |
| Its value could not be read | Open **Settings › Passwords** and save the password again. |

Iamb cannot check what arrived: a password field shows dots, and it does not let other programs
read it. If a password is not accepted in one app, add a key delay for that app (see
[Settings](settings.md#typing)).

## Where passwords are kept

- Each password is kept in your system's password store: **Credential Manager** on Windows, the
  **Keychain** on macOS. Iamb's library holds only its name.
- Passwords are never synced, exported or written to a log.
- Anyone who can sign in to your user account can read the system's password store. Lock your
  computer when you leave it.
- Removing a password in Iamb removes it from the system's store. Uninstalling Iamb does not:
  remove your passwords in Iamb first.

## Websites

Iamb cannot tell which website a browser shows. A password manager's browser extension refuses
to fill your bank password on a fake copy of your bank's page; Iamb would type it. For signing in
to websites, the browser's own password manager or a password manager such as Bitwarden is
safer. Iamb's passwords suit apps, terminals and pages those cannot fill.

## Related

- [Search](search.md)
- [Privacy](privacy.md)
- [Exclusions](exclusions.md)
