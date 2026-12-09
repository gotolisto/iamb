#!/usr/bin/env bash
# Checks the split of ADR-0036 points 1 and 2 in the app's sources: the sync library (libiamb_sync_ffi.so, Kotlin
# package uniffi.iamb_sync_ffi) is used only by code of the ":sync" process, and every component of that code is
# declared in ":sync" and nothing else is. CI runs it; `crates/iamb-service/tests/no_network.rs` checks the other
# half (the main process's library has no networking crate). At run time SyncProcess refuses to load the sync
# library outside ":sync".
#
# With an argument, the manifest of the built APK (decoded, e.g. `apkanalyzer manifest print`), it checks that
# manifest too: there every component a library declares (Firebase, Google Play services, AndroidX) must run in
# ":sync" as well, which the build arranges (SyncProcessManifest in app/build.gradle.kts).
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
src="$here/app/src/main/java/com/gotolisto/iamb"
fail=0

# 1. Only the sync process's files may touch the sync library, Firebase or Google Play Billing. SyncRequests.kt is shared by both
#    processes.
for f in "$src"/*.kt "$src/sync/SyncRequests.kt"; do
  if grep -qE 'uniffi\.iamb_sync_ffi|com\.google\.firebase|com\.google\.android\.gms|com\.android\.billingclient' "$f"; then
    echo "error: ${f#"$here"/} uses the sync library, Firebase or Billing, but runs in the main process" >&2
    fail=1
  fi
done

# 2. The main process's files start the sync code only by name or through SyncRequests.
for f in "$src"/*.kt; do
  if grep -nE '\b(SyncProcess|KeystoreVault|SyncJob|AccountActivity|LiveService|IambMessagingService|Push|PlansActivity|PlanCheck|PlayBilling)\b' "$f" | grep -v '"com\.gotolisto\.iamb\.sync\.' >&2; then
    echo "error: ${f#"$here"/} refers to code of the sync process (start it by name instead)" >&2
    fail=1
  fi
done

# 3. Components: the app's ".sync." ones in ":sync", its other ones in the main process, and every library's in
#    ":sync" (in the built APK's manifest, given as the argument).
python3 - "$here/app/src/main/AndroidManifest.xml" "$@" <<'PY' || fail=1
import sys
import xml.etree.ElementTree as ET
A = "{http://schemas.android.com/apk/res/android}"
APP = "com.gotolisto.iamb."
bad = False
for path in sys.argv[1:]:
    app = ET.parse(path).getroot().find("application")
    seen = 0
    for c in app:
        if c.tag not in ("activity", "service", "receiver", "provider", "activity-alias"):
            continue
        seen += 1
        name, process = c.get(A + "name", ""), c.get(A + "process")
        full = APP + name[1:] if name.startswith(".") else name
        if c.tag == "activity-alias":
            if not full.startswith(APP) or full.startswith(APP + "sync."):
                print(f"error: {path}: the alias {name} is not one of the main process's", file=sys.stderr); bad = True
        elif full.startswith(APP + "sync.") or not full.startswith(APP):
            if process != ":sync":
                print(f"error: {path}: {name} must run in :sync", file=sys.stderr); bad = True
        elif process is not None:
            print(f"error: {path}: {name} must run in the main process", file=sys.stderr); bad = True
    if seen == 0:
        print(f"error: {path}: no components (not a manifest?)", file=sys.stderr); bad = True
sys.exit(1 if bad else 0)
PY

if [ "$fail" -ne 0 ]; then
  exit 1
fi
echo "sync split: ok"
