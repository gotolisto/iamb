# Passwords

Iamb can keep passwords and type them into password fields for you: the boxes that show dots or
asterisks instead of what you type. It works like a snippet: you type a short abbreviation in the
password field, and Iamb replaces it with the password.

On macOS, Iamb keeps passwords but does not type them yet: macOS hides typing tools from password
fields in a way Iamb cannot work with safely today.

## Why passwords are not snippets

Snippets never expand in password fields: a snippet could otherwise type its text where a
password belongs. Snippets also keep their text in your library file, which can be synced.
Passwords are saved separately, in your system's password store, and only their abbreviations are
recognised in password fields.

## Add a password

1. Open **Settings** and choose **Passwords**.
2. Click **Add password…**.
3. Give it a **Name**, for example **Bank sign-in**.
4. Give it an **Abbreviation**, for example `;bank`. Start it with a sign such as `;`, so that a
   password you type yourself does not set it off.
5. Type the **Password**. **Show** lets you check what you typed.
6. Leave **Any field** off unless you need it (see below), then click **Save**.

The list shows each password's name, abbreviation and dots. Iamb never shows a saved password
again. To change it, click **Change…** and type a new one; leave the box empty to keep the saved
one.

A password has at most 256 characters and cannot contain a line break or a tab.

## Type a password

1. Click into the password field of the app or the web page.
2. Type the abbreviation, then a space: `;bank` and Space.

Iamb deletes what you typed and types the password, key by key. It never puts it on the
clipboard. The abbreviation works only in password fields; typed anywhere else it stays as it is.

You can also open search with your search shortcut, type part of the password's name or
abbreviation, and press **Enter**. Passwords show a lock in search.

## Fields Iamb does not recognise as password fields

Some password prompts do not say what they are, for example `ssh`, `sudo` or `runas` in a
terminal, or a box a web page draws itself. The abbreviation does not work there. Turn on **Any
field** for that password and pick it in search instead. Take care that the cursor is in the right
place: in a chat, the password would be sent as a message.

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

## What Iamb reads in password fields

When no password has an abbreviation, Iamb reads nothing you type in password fields. Once one
does, Iamb keeps the last keys you typed in a password field in memory, as it does in every other
field, so it can recognise the abbreviation. They are never saved, logged or sent, and they are
cleared when you leave the field, press Enter or Tab, or an abbreviation expands. Remove the
abbreviations to go back to reading nothing there.

## Where passwords are kept

- Each password is kept in your system's password store: **Credential Manager** on Windows, the
  **Keychain** on macOS. Iamb's library holds only its name and abbreviation.
- Passwords are never synced, exported or written to a log.
- Anyone who can sign in to your user account can read the system's password store. Lock your
  computer when you leave it.
- Removing a password in Iamb removes it from the system's store. Uninstalling Iamb does not:
  remove your passwords in Iamb first.

## Websites

Iamb cannot tell which website a browser shows. A password manager's browser extension refuses
to fill your bank password on a fake copy of your bank's page; Iamb would type it. For signing in
to websites, the browser's own password manager or a password manager such as Bitwarden is
safer.

## Related

- [Search](search.md)
- [Privacy](privacy.md)
- [Exclusions](exclusions.md)
