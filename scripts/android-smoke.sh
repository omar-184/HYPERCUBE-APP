#!/usr/bin/env bash
# Starts Hypercube on a running Android emulator and checks that it opens
# (no crash, no "not responding"), then opens a PDF sent to it with "Open
# with". Leaves the log and screenshots in out/android-smoke for CI to keep.
# Usage: scripts/android-smoke.sh APK
set -uo pipefail

apk="$1"
out="out/android-smoke"
pkg="app.hypercube"
mkdir -p "$out"
fail=0

adb logcat -c
# A slow emulator says that its own Home app "isn't responding", over
# everything else, and nothing under it can be pressed. Such messages stay
# away; when it is this app that stops, the log at the end still tells.
adb shell settings put global hide_error_dialogs 1
adb install -r "$apk" || { echo "install failed"; exit 1; }

# 1. open the app and give it time to show Home
adb shell am start -W -n "$pkg/.HypercubeActivity" | tee "$out/start.txt"
for i in 1 2 3 4 5; do
  sleep 5
  echo "after $((i * 5)) s: pid $(adb shell pidof "$pkg" || echo none)"
done
adb exec-out screencap -p > "$out/1-home.png"

# 2. a PDF sent with "Open with"
python3 - "$out/test.pdf" <<'PY'
import sys
objs = [b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
        None,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"]
text = b"BT /F1 36 Tf 72 700 Td (Hypercube test page) Tj ET"
objs[3] = b"<< /Length %d >>\nstream\n" % len(text) + text + b"\nendstream"
pdf = b"%PDF-1.4\n"
offs = []
for i, o in enumerate(objs, 1):
    offs.append(len(pdf))
    pdf += b"%d 0 obj\n" % i + o + b"\nendobj\n"
x = len(pdf)
pdf += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
for o in offs:
    pdf += b"%010d 00000 n \n" % o
pdf += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, x)
open(sys.argv[1], "wb").write(pdf)
PY
dest="/sdcard/Android/data/$pkg/files/Documents"
adb shell mkdir -p "$dest"
adb push "$out/test.pdf" "$dest/test.pdf"
adb shell am start -a android.intent.action.VIEW -t application/pdf \
  -d "file://$dest/test.pdf" -n "$pkg/.HypercubeActivity"
sleep 15
adb exec-out screencap -p > "$out/2-pdf.png"

# Android restarts the app's screen, in the same process, when the font size
# is changed: everything after this runs in the second one, as when a person
# closes the app and opens it again.
adb shell settings put system font_scale 1.15
sleep 12
adb shell settings put system font_scale 1.0
sleep 12
times="$(adb logcat -d -s Hypercube:V | grep -c 'activity created')"
echo "the app's screen was made $times times"
[ "$times" -ge 2 ] || { echo "it was not restarted: nothing was checked"; fail=1; }

# Taps the first element on screen whose text or description matches
# (a regular expression), as found by uiautomator; fails when none does.
tap() {
  look_and_tap "$1"
  local told=$?
  if [ "$told" = 2 ]; then
    echo "closed a message about another app"
    sleep 3
    look_and_tap "$1"
    told=$?
  fi
  return "$told"
}

look_and_tap() {
  adb shell uiautomator dump /sdcard/ui.xml > /dev/null 2>&1
  adb pull /sdcard/ui.xml "$out/ui.xml" > /dev/null 2>&1
  python3 - "$out/ui.xml" "$1" <<'PY'
import re, subprocess, sys, xml.etree.ElementTree as ET
want = re.compile(sys.argv[2], re.I)
try:
    root = ET.parse(sys.argv[1]).getroot()
except Exception as e:
    print("no screen dump:", e); sys.exit(1)
# One that was there before: let the other app be, and look again.
if any("isn't responding" in (n.get("text") or "") and "Hypercube" not in n.get("text") for n in root.iter("node")):
    for n in root.iter("node"):
        if n.get("text") == "Close app":
            x1, y1, x2, y2 = map(int, re.findall(r"\d+", n.get("bounds")))
            subprocess.run(["adb", "shell", "input", "tap", str((x1 + x2) // 2), str((y1 + y2) // 2)])
            sys.exit(2)
for n in root.iter("node"):
    label = (n.get("text") or "") + " " + (n.get("content-desc") or "")
    if want.search(label.strip()):
        x1, y1, x2, y2 = map(int, re.findall(r"\d+", n.get("bounds")))
        print("tapping", label.strip(), "at", (x1 + x2) // 2, (y1 + y2) // 2)
        subprocess.run(["adb", "shell", "input", "tap", str((x1 + x2) // 2), str((y1 + y2) // 2)])
        sys.exit(0)
print("nothing on screen matches", sys.argv[2])
print(" | ".join(sorted({(n.get("text") or n.get("content-desc") or "") for n in root.iter("node")} - {""}))[:1500])
sys.exit(1)
PY
}

# 3. Open a file: the system file picker, then the file chosen in it
adb push "$out/test.pdf" /sdcard/Download/picked.pdf
adb shell am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d file:///sdcard/Download/picked.pdf > /dev/null
adb shell am start -n "$pkg/.HypercubeActivity" --es hypercube.test open
sleep 8
adb exec-out screencap -p > "$out/3-picker.png"
if ! tap '^picked'; then
  tap 'Show roots|Downloads' && sleep 3 && tap '^Downloads' ; sleep 3
  tap '^picked' || { echo "could not choose the file in the picker"; fail=1; }
fi
sleep 12
adb exec-out screencap -p > "$out/4-picked.png"

# ... and Save reaches the chosen file itself, not only the app's copy
printf '# Notes\n' > "$out/notes.md"
adb push "$out/notes.md" /sdcard/Download/notes.md
adb shell am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d file:///sdcard/Download/notes.md > /dev/null
adb shell am start -n "$pkg/.HypercubeActivity" --es hypercube.test open
sleep 8
if ! tap '^notes'; then
  tap 'Show roots|Downloads' && sleep 3 && tap '^Downloads' ; sleep 3
  tap '^notes' || { echo "could not choose the notes in the picker"; fail=1; }
fi
sleep 10
adb shell am start -n "$pkg/.HypercubeActivity" --es hypercube.test save
sleep 8
adb exec-out screencap -p > "$out/4b-saved.png"
if adb shell cat /sdcard/Download/notes.md | grep -q checked; then
  echo "Save changed the file that was opened"
else
  echo "Save did not reach the file that was opened"
  fail=1
fi

# 4. Scan photos, then the camera (with the camera permission granted
# the way a person would)
adb shell am start -n "$pkg/.HypercubeActivity" --es hypercube.test scan
sleep 8
adb shell input keyevent KEYCODE_BACK   # no photos: leave the picker
sleep 4
adb exec-out screencap -p > "$out/5-scan.png"
adb shell am start -n "$pkg/.HypercubeActivity" --es hypercube.test camera
sleep 6
tap '^While using the app$' || tap '^Only this time$' || tap '^Allow$' || true
sleep 12
adb exec-out screencap -p > "$out/6-camera.png"

# 5. a word typed in a new sheet, and the copy that is made of unsaved work
# after a minute. Versions up to 0.4.0 made folders without end here, and
# froze; what they left kept the next start on a blank page.
said() { adb logcat -d -s Hypercube:V | grep -c "$1"; }
adb shell am start -n "$pkg/.HypercubeActivity" --es hypercube.test sheet
sleep 10
adb shell input text hello
sleep 3
adb shell input keyevent KEYCODE_ENTER
sleep 3
adb exec-out screencap -p > "$out/6b-sheet.png"
for i in $(seq 1 20); do
  [ "$(said 'unsaved work copied')" -gt 0 ] && break
  sleep 5
done
if [ "$(said 'unsaved work copied')" = 0 ]; then
  echo "no copy was made of the sheet that was typed in"
  fail=1
fi
adb shell am start -n "$pkg/.HypercubeActivity" --es hypercube.test leftovers
for i in $(seq 1 24); do
  sleep 5
  [ "$(said 'leftovers made')" -gt 0 ] && break
done
[ "$(said 'leftovers made')" -gt 0 ] || { echo "the app did not answer after typing in a sheet"; fail=1; }
adb shell am force-stop "$pkg"
sleep 2
starts="$(said 'window set up, running')"
adb shell am start -W -n "$pkg/.HypercubeActivity"
for i in $(seq 1 6); do
  sleep 5
  [ "$(said 'window set up, running')" -gt "$starts" ] && break
done
if [ "$(said 'window set up, running')" -gt "$starts" ]; then
  echo "opened again beside what 0.4.0 leaves behind"
else
  echo "the app did not open again after it stopped with unsaved work"
  fail=1
fi
for i in $(seq 1 12); do
  [ "$(said 'offering 1 unsaved')" -gt 0 ] && break
  sleep 5
done
if [ "$(said 'offering 1 unsaved')" = 0 ]; then
  echo "the unsaved sheet was not offered"
  fail=1
fi
sleep 3
adb exec-out screencap -p > "$out/6c-again.png"

# 6. an update installed from inside the app (the same APK again, which
# Android treats the same way): Android asks, then replaces the app
installed() { adb shell dumpsys package "$pkg" | grep -m1 lastUpdateTime; }
before="$(installed)"
adb push "$apk" "$dest/update.apk" > /dev/null
adb shell appops set "$pkg" REQUEST_INSTALL_PACKAGES allow
adb shell am start -n "$pkg/.HypercubeActivity" --es hypercube.test update
for i in 1 2 3 4 5 6; do
  sleep 5
  adb exec-out screencap -p > "$out/7-update.png"
  tap '^(Update|Install)$' && break
done
for i in 1 2 3 4 5 6 7 8; do
  sleep 5
  [ "$(installed)" != "$before" ] && break
done
if [ "$(installed)" = "$before" ]; then
  echo "the update was not installed"
  fail=1
else
  echo "updated from inside the app: $before ->$(installed)"
fi
# the updated app opens
adb shell am start -W -n "$pkg/.HypercubeActivity"
sleep 15
adb exec-out screencap -p > "$out/8-updated.png"

# 9. the screen keyboard in a new document and a new presentation: closed
# with Back, it opens again when the text is tapped
adb shell pm clear "$pkg"   # no question about unsaved work in the way
adb shell am start -W -n "$pkg/.HypercubeActivity"
sleep 15
adb shell settings put secure show_ime_with_hard_keyboard 1
asked() { adb logcat -d | grep -c "ImeTracker: $pkg.*onRequestShow at ORIGIN_CLIENT"; }
keyboard_is() {
  for _ in 1 2 3 4 5 6; do
    adb shell dumpsys input_method | grep -q "mInputShown=$1" && return 0
    sleep 2
  done
  return 1
}
size="$(adb shell wm size | grep -o '[0-9]*x[0-9]*' | tail -1)"
for kind in word slides; do
  # The slide lies in the middle of the screen. The tap goes inside its
  # title's box: at its edge it would pick the box and not its text.
  [ "$kind" = word ] && down=40 || down=48
  at="$((${size%x*} / 2)) $((${size#*x} * down / 100))"
  adb shell am start -n "$pkg/.HypercubeActivity" --es hypercube.test "$kind"
  sleep 10
  adb shell input tap $at
  sleep 2
  keyboard_is true || { echo "$kind: no keyboard to begin with"; fail=1; }
  adb exec-out screencap -p > "$out/9-$kind-first.png"
  adb shell input keyevent KEYCODE_BACK
  keyboard_is false || { echo "$kind: Back did not close the keyboard"; fail=1; }
  sleep 2
  adb exec-out screencap -p > "$out/9-$kind-closed.png"
  before="$(asked)"
  adb shell input tap $at
  if keyboard_is true; then
    echo "$kind: a tap brings the keyboard back (asked for $(($(asked) - before)) times)"
  else
    echo "$kind: the keyboard did not come back after a tap"
    fail=1
  fi
  sleep 2
  adb exec-out screencap -p > "$out/9-$kind-again.png"
  for f in "$out/9-$kind"-*.png; do
    if command -v convert > /dev/null && [ -s "$f" ]; then
      echo "--- $(basename "$f") (JPEG, base64)"
      convert "$f" -resize 360x -quality 60 jpg:- | base64 -w0
      echo
    fi
  done
done

# small copies of the screenshots in the log, for reading where the
# artifacts cannot be downloaded
for f in "$out"/1-home.png "$out"/2-pdf.png "$out"/3-picker.png "$out"/4-picked.png "$out"/4b-saved.png "$out"/5-scan.png "$out"/6-camera.png "$out"/6b-sheet.png "$out"/6c-again.png "$out"/7-update.png "$out"/8-updated.png; do
  if command -v convert > /dev/null && [ -s "$f" ]; then
    echo "--- $(basename "$f") (JPEG, base64)"
    convert "$f" -resize 360x -quality 60 jpg:- | base64 -w0
    echo
  fi
done

# 7. what happened
adb logcat -d > "$out/logcat.txt"
adb logcat -d -s Hypercube:V > "$out/hypercube-log.txt"
adb shell dumpsys activity processes > "$out/processes.txt" 2>&1
if grep -E "ANR in $pkg|FATAL EXCEPTION|Fatal signal|crashed:" "$out/logcat.txt"; then
  echo "the app crashed or stopped responding"
  fail=1
fi
if ! adb shell pidof "$pkg" > /dev/null; then
  echo "the app is not running"
  fail=1
fi
# why the app stopped, as Android recorded it
adb shell dumpsys activity exit-info "$pkg" > "$out/exit-info.txt" 2>&1
echo "--- exit info"; head -60 "$out/exit-info.txt"
echo "--- the app's own log"
cut -c1-300 "$out/hypercube-log.txt"
echo "--- related log"
grep -iE "hypercube|AndroidRuntime|DEBUG *:|libc *:|ANR|native_activity|NativeActivity|slint|crash" "$out/logcat.txt" \
  | grep -vE "WindowManager|Transition|TopTaskTracker|ContentCapture|UserRestrictions" | cut -c1-400 | tail -150
exit "$fail"
