#!/usr/bin/env bash
# Checks the split of ADR-0036 points 1 and 2 in the app's sources: the sync library (libiamb_sync_ffi.so, Kotlin
# package uniffi.iamb_sync_ffi) is used only by code of the ":sync" process, and every component of that code is
# declared in ":sync" and nothing else is. CI runs it; `crates/iamb-service/tests/no_network.rs` checks the other
# half (the main process's library has no networking crate). At run time SyncProcess refuses to load the sync
# library outside ":sync".
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
src="$here/app/src/main/java/com/gotolisto/iamb"
fail=0

# 1. Only the sync process's files may touch the sync library. SyncRequests.kt is shared by both processes.
for f in "$src"/*.kt "$src/sync/SyncRequests.kt"; do
  if grep -q 'uniffi\.iamb_sync_ffi' "$f"; then
    echo "error: ${f#"$here"/} uses the sync library, but runs in the main process" >&2
    fail=1
  fi
done

# 2. The main process's files start the sync code only by name or through SyncRequests.
for f in "$src"/*.kt; do
  if grep -nE '\b(SyncProcess|KeystoreVault|SyncJob|AccountActivity)\b' "$f" | grep -v '"com\.gotolisto\.iamb\.sync\.' >&2; then
    echo "error: ${f#"$here"/} refers to code of the sync process (start it by name instead)" >&2
    fail=1
  fi
done

# 3. Components: ".sync." ones in ":sync", every other one in the main process.
python3 - "$here/app/src/main/AndroidManifest.xml" <<'PY' || fail=1
import sys
import xml.etree.ElementTree as ET
A = "{http://schemas.android.com/apk/res/android}"
app = ET.parse(sys.argv[1]).getroot().find("application")
bad = False
for c in app:
    if c.tag not in ("activity", "service", "receiver", "provider", "activity-alias"):
        continue
    name, process = c.get(A + "name", ""), c.get(A + "process")
    if name.startswith(".sync.") and process != ":sync":
        print(f"error: {name} must run in :sync", file=sys.stderr); bad = True
    if not name.startswith(".sync.") and process is not None:
        print(f"error: {name} must run in the main process", file=sys.stderr); bad = True
sys.exit(1 if bad else 0)
PY

if [ "$fail" -ne 0 ]; then
  exit 1
fi
echo "sync split: ok"
