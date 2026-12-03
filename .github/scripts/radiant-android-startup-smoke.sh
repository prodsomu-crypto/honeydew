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
if ! adb -s "$serial" shell am start -W -n dev.daijro.honeydew/.HoneydewActivity > "$diag/activity-start.txt" 2>&1; then
  start_status=$?
fi

# Allow delayed JNI/native initialization and first-frame work to complete.
sleep 25
adb -s "$serial" logcat -d -v threadtime > "$diag/logcat.txt" 2>&1 || true
adb -s "$serial" shell dumpsys activity activities > "$diag/activities.txt" 2>&1 || true
adb -s "$serial" shell dumpsys package dev.daijro.honeydew > "$diag/package.txt" 2>&1 || true
adb -s "$serial" exec-out screencap -p > "$diag/startup.png" 2>/dev/null || true

pid="$(adb -s "$serial" shell pidof dev.daijro.honeydew 2>/dev/null | tr -d '\r' || true)"
printf 'pid=%s\nstart_exit=%s\n' "$pid" "$start_status" > "$diag/result.txt"

if [ "$start_status" -ne 0 ] || [ -z "$pid" ]; then
  echo "Honeydew did not remain alive after launch."
  cat "$diag/activity-start.txt" || true
  grep -Ein 'FATAL EXCEPTION|Fatal signal|SIGSEGV|UnsatisfiedLinkError|JNI DETECTED ERROR|Honeydew could not start' "$diag/logcat.txt" | tail -n 100 || true
  exit 1
fi

if grep -Eiq 'FATAL EXCEPTION|Fatal signal|SIGSEGV|UnsatisfiedLinkError|JNI DETECTED ERROR|Honeydew could not start' "$diag/logcat.txt"; then
  echo "Crash or native-startup error detected in logcat."
  grep -Ein 'FATAL EXCEPTION|Fatal signal|SIGSEGV|UnsatisfiedLinkError|JNI DETECTED ERROR|Honeydew could not start' "$diag/logcat.txt" | tail -n 100
  exit 1
fi

echo "Honeydew stayed alive for 25 seconds after a cold start (pid $pid)."
test -s "$diag/startup.png"
