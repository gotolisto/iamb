# Sync

Sync keeps the same snippets on each computer and phone where you sign in with the same email
address. It is being built: you can [sign in](accounts.md) from **Settings → Account**, and Iamb
then stores this computer's snippets on its sync server. The Android test build can sign in too,
and add, change and delete snippets on the phone. Shared folders come later.

On the phone, a change made on a computer arrives within seconds while the app is open, and also
while it is closed, through an empty push message (see [Privacy](privacy.md#on-an-android-phone)).
A phone without Google Play services, or one in deep sleep, gets it at the next sync, within 15
minutes, or at once with **Sync now** in **Settings → Account**.

Until you sign in, your library lives on each computer on its own and Iamb connects to no server.
Use [import and export](import-export.md) to copy it by hand.

What syncing sends, and who can read it, is in [Privacy](privacy.md#what-leaves-your-computer).
