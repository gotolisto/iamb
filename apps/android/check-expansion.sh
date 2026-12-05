#!/usr/bin/env bash
# Runs apps/android/checks/ExpansionCheck.kt on this computer (Linux or macOS) against the real engine:
# the expansion logic of the Accessibility service, the text menu and the keyboard, without a phone.
# Needs build-rust.sh to have run (host library and Kotlin bindings), `kotlinc` and `java` (CI's Ubuntu
# runner has both), and network access to Maven Central for JNA the first time.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
work="$root/target/android-check"
mkdir -p "$work"

jna="$work/jna-5.17.0.jar"
[ -s "$jna" ] || curl -sfL --retry 4 --retry-delay 5 --retry-all-errors -o "$jna" https://repo1.maven.org/maven2/net/java/dev/jna/jna/5.17.0/jna-5.17.0.jar

src="$here/app/src/main/java"
kotlinc -nowarn -jvm-target 17 -cp "$jna" -d "$work/classes.jar" \
  "$src/uniffi" "$src/com/gotolisto/iamb/Expansion.kt" "$src/com/gotolisto/iamb/Examples.kt" \
  "$here/checks/ExpansionCheck.kt"

case "$(uname -s)" in
  Darwin) export DYLD_LIBRARY_PATH="$root/target/debug" ;;
esac
kotlin_lib="$(dirname "$(readlink -f "$(command -v kotlinc)")")/../lib/kotlin-stdlib.jar"
java -Djna.library.path="$root/target/debug" -cp "$work/classes.jar:$jna:$kotlin_lib" ExpansionCheckKt
