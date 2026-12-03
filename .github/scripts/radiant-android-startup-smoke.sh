#!/bin/sh
# Runs inside the Android emulator. Keep this as a separate script because
# android-emulator-runner executes each line of its "script" input separately.
set -eu

workspace="${1:?workspace path argument is required}"
diag="$workspace/startup-diagnostics"
apk="$workspace/target/honeydew-android-0.5.6-arm64-base.apk"
serial="emulator-5554"

mkdir -p "$diag"
test -s "$apk"

# Wait for the emulator and recover ADB if it initially appears offline.
adb start-server
connected=0
attempt=1
while [ "$attempt" -le 20 ]; do
  state="$(adb -s "$serial" get-state 2>/dev/null || true)"
  if [ "$state" = "device" ]; then
    connected=1
    break
  fi
  adb reconnect offline >/dev/null 2>&1 || true
  adb start-server >/dev/null 2>&1 || true
  sleep 2
  attempt=$((attempt + 1))
done
adb devices -l > "$diag/adb-devices.txt" 2>&1 || true
if [ "$connected" -ne 1 ]; then
  echo "ADB could not connect to $serial after 20 attempts."
  cat "$diag/adb-devices.txt"
  exit 1
fi

adb -s "$serial" shell getprop ro.build.version.release > "$diag/android-version.txt"
adb -s "$serial" shell getprop ro.product.cpu.abilist > "$diag/emulator-abis.txt"
adb -s "$serial" shell getprop ro.dalvik.vm.native.bridge > "$diag/native-bridge.txt"
adb -s "$serial" shell getprop sys.boot_completed > "$diag/boot-completed.txt"

if ! adb -s "$serial" install -r "$apk" > "$diag/install.txt" 2>&1; then
  cat "$diag/install.txt"
  exit 1
fi

adb -s "$serial" logcat -c
start_status=0
adb -s "$serial" shell am start -W -n dev.daijro.honeydew/.HoneydewActivity --ez radiant_ui_smoke true > "$diag/activity-start.txt" 2>&1 || start_status=$?

# The opt-in native smoke test creates, paints, syncs params and destroys every
# JUCE editor (IDs 2000-2031). It reports per-effect progress to logcat.
elapsed=0
complete=0
while [ "$elapsed" -lt 180 ]; do
  adb -s "$serial" logcat -d -v threadtime > "$diag/logcat-progress.txt" 2>&1 || true
  if grep -Eq 'HoneydewRadiantSmoke.*COMPLETE 32/32' "$diag/logcat-progress.txt"; then
    complete=1
    break
  fi
  if grep -Eiq 'HoneydewRadiantSmoke.*FAIL|FATAL EXCEPTION|Fatal signal|SIGSEGV|UnsatisfiedLinkError|JNI DETECTED ERROR' "$diag/logcat-progress.txt"; then
    break
  fi
  sleep 3
  elapsed=$((elapsed + 3))
done

adb -s "$serial" logcat -d -v threadtime > "$diag/logcat.txt" 2>&1 || true
adb -s "$serial" shell dumpsys activity activities > "$diag/activities.txt" 2>&1 || true
adb -s "$serial" shell dumpsys package dev.daijro.honeydew > "$diag/package.txt" 2>&1 || true
adb -s "$serial" exec-out screencap -p > "$diag/startup.png" 2>/dev/null || true

pid="$(adb -s "$serial" shell pidof dev.daijro.honeydew 2>/dev/null | tr -d '\r' || true)"
printf 'pid=%s\nstart_exit=%s\nsmoke_complete=%s\nwaited_seconds=%s\n' "$pid" "$start_status" "$complete" "$elapsed" > "$diag/result.txt"

if [ "$start_status" -ne 0 ] || [ -z "$pid" ]; then
  echo "Honeydew did not remain alive after launch."
  cat "$diag/activity-start.txt" || true
  grep -Ein 'FATAL EXCEPTION|Fatal signal|SIGSEGV|UnsatisfiedLinkError|JNI DETECTED ERROR|Honeydew could not start|HoneydewRadiantSmoke' "$diag/logcat.txt" | tail -n 120 || true
  exit 1
fi

if [ "$complete" -ne 1 ]; then
  echo "Radiant editor smoke test did not complete all 32 effects."
  grep -Ein 'HoneydewRadiantSmoke|FATAL EXCEPTION|Fatal signal|SIGSEGV|UnsatisfiedLinkError|JNI DETECTED ERROR' "$diag/logcat.txt" | tail -n 160 || true
  exit 1
fi

if grep -Eiq 'FATAL EXCEPTION|Fatal signal|SIGSEGV|UnsatisfiedLinkError|JNI DETECTED ERROR|HoneydewRadiantSmoke.*FAIL' "$diag/logcat.txt"; then
  echo "Crash or Radiant editor error detected in logcat."
  grep -Ein 'HoneydewRadiantSmoke|FATAL EXCEPTION|Fatal signal|SIGSEGV|UnsatisfiedLinkError|JNI DETECTED ERROR' "$diag/logcat.txt" | tail -n 160
  exit 1
fi

echo "Honeydew stayed alive and all 32 Radiant JUCE editors created, rendered and destroyed (pid $pid)."
test -s "$diag/startup.png"
