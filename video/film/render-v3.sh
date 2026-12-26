#!/usr/bin/env bash
# Renders one format of the v3 film in parallel segments, then joins them, adds the soundtrack and
# bakes the poster in as frame 0:  bash render-v3.sh 45|169
# After a small change, redo only some segments (0 to 3):  bash render-v3.sh 45 2
set -euo pipefail
cd "$(dirname "$0")"
F=$1; ID=Showcase$F; D=out/seg$F; N=4; TOTAL=4395; ONLY=${*:2}
[ -n "$ONLY" ] || rm -rf "$D"; mkdir -p "$D"
npx remotion bundle src/index.ts --out-dir "$D/bundle" --log=error
pids=()
for i in $(seq 0 $((N - 1))); do
  [ -z "$ONLY" ] || [[ " $ONLY " == *" $i "* ]] || continue
  a=$((TOTAL * i / N)); b=$((TOTAL * (i + 1) / N - 1))
  npx remotion render "$D/bundle" "$ID" "$D/$i.mp4" --frames=$a-$b --codec=h264 --crf=14 --jpeg-quality=95 --muted --concurrency=${CONC:-4} --props='{"audio":false}' --log=error & pids+=($!)
done
for p in "${pids[@]}"; do wait "$p"; done
for i in $(seq 0 $((N - 1))); do echo "file '$i.mp4'"; done > "$D/list.txt"
P=7.4   # poster: "Just talk." at full width
ffmpeg -v error -y -f concat -i "$D/list.txt" -c copy "$D/all.mp4"
ffmpeg -v error -y -ss $P -i "$D/all.mp4" -frames:v 1 "out/voxora-v3-$F-poster.png"
ffmpeg -v error -y -i "$D/all.mp4" -framerate 60 -i "out/voxora-v3-$F-poster.png" -i public/audio/showcase.wav -filter_complex \
  "[1:v]format=yuv420p,setsar=1[p];[0:v]trim=start_frame=1,setpts=PTS-STARTPTS,setsar=1[r];[p][r]concat=n=2:v=1,setparams=range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709[o]" \
  -map "[o]" -map 2:a -c:v libx264 -crf 17 -preset medium -pix_fmt yuv420p -color_range tv -colorspace bt709 -color_primaries bt709 -color_trc bt709 \
  -c:a aac -b:a 192k -movflags +faststart -shortest "out/voxora-v3-$F.mp4"
ffmpeg -v error -y -i "out/voxora-v3-$F.mp4" -c:v copy -an -movflags +faststart "out/voxora-v3-$F-silent.mp4"
echo "done $F: $(ffprobe -v error -count_packets -select_streams v -show_entries stream=nb_read_packets -of csv=p=0 "out/voxora-v3-$F.mp4") frames"; ls -la out/voxora-v3-$F*
