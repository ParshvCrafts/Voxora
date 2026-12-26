#!/usr/bin/env bash
# Dense frame strips around chosen beats of a finished film, to check every transition by eye:
#   bash strips.sh out/film.mp4 out/strips.jpg 3.0 6.4 9.5 ...     (each row: 11 frames, 0.05 s apart)
set -euo pipefail
IN=$1; OUT=$2; shift 2; D="$OUT.tmp"; rm -rf "$D"; mkdir -p "$D"; i=0
for b in "$@"; do
  t=$(awk "BEGIN{print $b*60/122.06}")
  ffmpeg -v error -y -threads 2 -ss "$t" -t 0.6 -i "$IN" -vf "fps=20,scale=200:-2,tile=11x1:padding=3" -frames:v 1 "$D/$(printf %02d $i).png" &
  i=$((i + 1)); if ((i % 8 == 0)); then wait; fi
done; wait
ffmpeg -v error -y -i "$D/%02d.png" -vf "tile=1x$i:padding=4:color=magenta" -frames:v 1 -q:v 3 "$OUT"; rm -rf "$D"
