#!/bin/bash
# Two real dictations on a Mac: hold Right Option, play speech into a virtual microphone, let go,
# and see that the words were recognized and pasted into TextEdit. For CI only: it writes to the
# privacy database (granting what a user would click), which needs System Integrity Protection off.
#   scripts/clean-mac.sh <Voxora.app> <result folder>
set -uo pipefail
APP=$1 OUT=$2 DATA="$HOME/Library/Application Support/Voxora"
mkdir -p "$OUT" "$DATA/models"
HF=https://huggingface.co
curl -sSfL -o "$DATA/models/ggml-small.en-q8_0.bin" $HF/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q8_0.bin &
curl -sSfL -o "$DATA/models/ggml-silero-v6.2.0.bin" $HF/ggml-org/whisper-vad/resolve/main/ggml-silero-v6.2.0.bin &
wait
# CPU: the virtual GPU of a CI Mac takes 31 s for 2 s of audio. Voice detection still uses it, so one
# dictation takes a minute or two there; live words would only add to the queue.
cat > "$DATA/settings.json" <<J
{"asr":{"model":"ggml-small.en-q8_0.bin","use_gpu":false,"live_preview":false},"llm":{"enabled":false},"onboarded":true,"tuned":true,"autostart":false}
J
grant() { # service, database
  sudo sqlite3 "$2" "INSERT OR REPLACE INTO access (service,client,client_type,auth_value,auth_reason,auth_version,indirect_object_identifier) VALUES ('$1','dev.voxora.desktop',0,2,3,1,'UNUSED');"
}
grant kTCCServiceAccessibility "/Library/Application Support/com.apple.TCC/TCC.db"
[ "${MIC_GRANT:-yes}" = no ] || grant kTCCServiceMicrophone "$HOME/Library/Application Support/com.apple.TCC/TCC.db"
sudo killall tccd 2>/dev/null; sleep 1

cat > /tmp/key.swift <<'S'
import CoreGraphics
import Foundation
if CommandLine.arguments[1] == "save" { // Cmd+S
    for d in [true, false] {
        let s = CGEvent(keyboardEventSource: nil, virtualKey: 1, keyDown: d)!
        s.flags = .maskCommand
        s.post(tap: .cghidEventTap)
        usleep(50000)
    }
    exit(0)
}
let down = CommandLine.arguments[1] == "down"
let e = CGEvent(keyboardEventSource: nil, virtualKey: 61, keyDown: down)!
e.type = .flagsChanged
e.flags = down ? .maskAlternate : []
e.post(tap: .cghidEventTap)
usleep(100000)
S
swiftc -o /tmp/key /tmp/key.swift
say -o /tmp/hello.aiff "Voxora works on the Mac, and this sentence was spoken into a microphone."
SwitchAudioSource -a; SwitchAudioSource -t output -s "BlackHole 2ch"; SwitchAudioSource -t input -s "BlackHole 2ch"

START=$(date "+%Y-%m-%d %H:%M:%S")
open "$APP"
for _ in $(seq 90); do curl -sf http://127.0.0.1:18181/health >/dev/null && break; sleep 1; done
sleep 8
echo "" > /tmp/target.txt; open -a TextEdit /tmp/target.txt; sleep 4
screencapture -x "$OUT/1-before.png"
count() { sqlite3 "$DATA/voxora.db" "SELECT count(*) FROM dictations WHERE status='inserted' AND final_text LIKE '%spoken into a microphone%'"; }
for n in 1 2; do # twice: the microphone must open again
  /tmp/key down; sleep 1; afplay /tmp/hello.aiff & sleep 3; screencapture -x "$OUT/2-listening-$n.png"; wait; sleep 0.5; /tmp/key up
  for _ in $(seq 100); do [ "$(count)" -ge $n ] && break; sleep 2; done
  sleep 1; screencapture -x "$OUT/3-after-$n.png"
done

cp "$DATA/logs/"*.log "$OUT/" 2>/dev/null
/usr/bin/log show --start "$START" --predicate 'process == "tccd" AND eventMessage CONTAINS[c] "voxora"' --style compact 2>/dev/null \
  | grep -iE "microphone|entitlement" | tail -15 | tee "$OUT/tcc.txt"
sqlite3 "$DATA/voxora.db" "SELECT id, status, total_ms, final_text FROM dictations"
tail -20 "$OUT"/voxora*.log
/tmp/key save; sleep 3
TEXT=$(cat /tmp/target.txt) # what TextEdit really received
echo "TextEdit now holds: ${TEXT:-nothing}"
N=$(echo "$TEXT" | grep -oi "spoken into a microphone" | wc -l)
[ "$N" -eq 2 ] && echo "PASS two real dictations, pasted into TextEdit" || { echo "FAIL real dictation ($N of 2 in TextEdit)"; exit 1; }
