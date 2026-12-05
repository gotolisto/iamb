# Accounts

You need an account only to sync. Iamb works without one, and nothing is sent anywhere until you
sign in. See [Get started](getting-started.md).

## Sign in

1. Open **Settings → Account**.
2. Type your email address and click **Email me a sign-in link**.
3. Open the email on the same computer and click the link. It opens in your browser, which tells
   you to go back to Iamb. Settings then shows **Signed in as** and your address.

There is no password. The link works once and only on the computer that asked for it, within
15 minutes. To stop waiting, click **Cancel**. If the link expired or was used already, ask for a
new one.

Before you sign in, know what syncing means: all the snippets on this computer are stored on
Iamb's sync server. They are encrypted on the way and on disk, but the server and the people who
run it can read them. What you type, fill-in values, usage counts, settings and your clipboard are
never sent. See [Privacy](privacy.md#what-leaves-your-computer).

The snippets already on this computer join your account when you sign in, and arrive on your
other devices. If two devices each had a folder of the same name at the top, they become one
folder, and a snippet that is exactly the same in both is kept once.

## While signed in

**Settings → Account** shows the address you signed in with and when the last sync finished.
**Sync now** syncs at once instead of waiting.

If the server ends the session, Iamb signs this computer out and says so in Settings. Sign in
again to keep syncing.

## Sign out

Click **Sign out…** and confirm. This computer stops syncing. Your snippets stay on this computer,
and on the server for your other devices. Snippets from folders that others shared with you are
removed from this computer.

## Sync is not available

Settings says **Sync is not available** when Iamb's sync helper is not running on this computer.
Restarting Iamb starts it again. A build of Iamb made without a sync server shows this all the
time.
