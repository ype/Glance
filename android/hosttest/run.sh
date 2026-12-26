#!/usr/bin/env bash
# Tests the JNI bridge on a desktop JVM: builds the library for this machine,
# compiles the app's real Native.java plus HostTest.java, and runs it.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"
cargo build --release --lib
out="$(mktemp -d)"
javac -d "$out" \
  android/app/src/main/java/io/github/ype/dailydashboard/Native.java \
  android/hosttest/io/github/ype/dailydashboard/HostTest.java
java -Djava.library.path="$root/target/release" -cp "$out" io.github.ype.dailydashboard.HostTest
