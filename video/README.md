# Demo video

## v3 (current): "Your voice is the light", 73 s, 4:5 and 16:9, with music

Script, shot list and claims: `video-v3.md`. Post text: `linkedin-post.md`. Shots use story
beats; `clock` in `film/public/showcase.json` maps them to film beats. Shots: `film/src/showcase/`.

1. Demo lines: `python speech3/make.py`, then `python ~/.claude/skills/product-video/scripts/tts.py
   speech3/script.json speech3/out --engine kokoro`, convert each to 16 kHz mono in `speech3/out16/`,
   `python speech3/env.py`. With the app running: `bench_eval --cases video/speech3/cases.json --audio
   video/speech3/out16 --runs 1 --detail --out video/speech3/audio-run.md` (the film shows this output).
2. In `film/`: `npm install`; Geist and GeistMono (OFL, github.com/google/fonts) in `public/fonts/`;
   app icons as SVG from simple-icons (v11 to v16) in `public/icons/`.
3. `python sound.py <house-vibez.mp3>` (track: `credits.md`) writes the soundtrack.
4. Check any beats in seconds: `node sheet.mjs Showcase45 out/sheet.jpg 6 0.4 12 26 43.5 88`.
5. `bash render-v3.sh 45` and `bash render-v3.sh 169` (start them a few seconds
   apart). Before: `node export-showcase-timeline.mjs` (reading-time gate). After: `qa_media.py`.

## v2 (superseded): silent launch film in Chrome

1. Speech: `python ~/.claude/skills/product-video/scripts/tts.py speech2/script.json speech2/out --engine kokoro`,
   then 16 kHz mono with a 1.2 s pink-noise lead as `speech2/out16/<id>.padded.wav` (see below for
   why). Lines were pre-screened with `bench_eval --cases speech2/cases-tech.json --audio speech2/out16`.
2. Release build running with `VOXORA_TEST_INJECTED=1`, mic = "CABLE Output", and an app rule
   `title_contains: "KaTeX"` -> Math. Nobody using the PC.
3. `PLAYWRIGHT=<path to playwright-core> CABLE_OUT="Speakers (2- VB-Audio Virtual Cable)" node capture-chrome.cjs p1 m1`
   (fresh Chrome profile; prints what was pasted; capture-chrome.ps1 aborts with Esc if Chrome loses focus).
4. `ffmpeg -i clips/p1.mkv -c:v libx264 -crf 12 -g 15 -an film/public/p1.mp4` (same for m1);
   download Archivo (`Archivo[wdth,wght].ttf`, OFL) from github.com/google/fonts to
   `film/public/fonts/Archivo.ttf`.
5. `cd film && npx remotion render Launch out/launch.mp4 --codec=h264 --crf=16 && bash finish-launch.sh`
   (poster as frame 0, silent master, README GIF, QA). Timing: `film/public/launch.json`;
   plan and claims: `video.md`.

## v1 (superseded)

A 4:5 launch video built from real recordings of the app. Every product shot is the real
Voxora window, the real HUD and real pasted output; the only staged part is the voice, which is
synthesized and labelled on screen.

## Re-capture (needs the PC to yourself for about a minute per clip)

1. Generate the speech: `python ~/.claude/skills/product-video/scripts/tts.py speech/script.json speech/out --engine kokoro`
   (Kokoro-82M, Apache-2.0), then convert each file to 16 kHz 16-bit mono in `speech/out16/` and
   prepend 1.2 s of faint pink noise as `<id>.padded.wav` (the virtual cable sends exact digital
   silence until the player starts, which a real mic never does, and that trips the "No sound
   from the mic" warning).
2. Run the release build with `VOXORA_TEST_INJECTED=1`, mic set to VB-Audio "CABLE Output",
   main window open on Home.
3. `powershell -File video/capture-clips.ps1 -Clip math|corr|code -Out "<cable playback name>"`.
   Each run prints what Voxora actually typed; a take is used only if that text is right.
   The script aborts (Esc, nothing pasted) if Voxora loses focus.

Lines were picked by first running candidate audio through `bench_eval` offline and keeping only
lines that passed (spoken "camel case ..." identifiers did not, see docs/ROADMAP.md).

## Render

```
cd video/film && npm install
# trim clips into public/plate.mp4 (offsets are the scene "from" values in public/film.json)
npx remotion render Film out/film.mp4 --codec=h264 --crf=18
```

Audio (dictation audio from the clips plus music) is mixed with ffmpeg afterwards; see
`credits.md` for sources and licences.

### Audio mix (before `film/finish.sh`)

Scene starts in the film: math 2.6 s, correction 15.1 s, list 31.5 s (clip trims 0.9-10.8,
0.9-14.7 and 2.3-21.5 s). Music is ducked under the dictation voice, then normalized to
-14 LUFS with a -3 dBTP ceiling (AAC adds about 1 dB):

```
ffmpeg -i clips/math.mkv -i clips/corr.mkv -i clips/code.mkv -i music/Wallpaper.mp3 -filter_complex "[0:a]atrim=0.9:10.8,asetpts=PTS-STARTPTS,aresample=48000,pan=stereo|c0=c0|c1=c0,adelay=2600|2600[a1];[1:a]atrim=0.9:14.7,asetpts=PTS-STARTPTS,aresample=48000,pan=stereo|c0=c0|c1=c0,adelay=15100|15100[a2];[2:a]atrim=2.3:21.5,asetpts=PTS-STARTPTS,aresample=48000,pan=stereo|c0=c0|c1=c0,adelay=31500|31500[a3];[a1][a2][a3]amix=inputs=3:normalize=0:duration=longest,apad=whole_dur=58.5[speech];[3:a]aresample=48000,atrim=0:58.5,asetpts=PTS-STARTPTS,afade=t=in:d=1,afade=t=out:st=56:d=2.5,volume=0.4[mus];[speech]asplit[sp1][sp2];[mus][sp1]sidechaincompress=threshold=0.03:ratio=10:attack=15:release=500[duck];[duck][sp2]amix=inputs=2:normalize=0:duration=first,atrim=0:58.5[mix]" -map "[mix]" -c:a pcm_s16le film/out/mix.wav
# pass 1: measure; pass 2: loudnorm=I=-14:TP=-3:LRA=11 with the measured_* values and linear=true -> film/out/mixn.wav
```

Outputs in `film/out/`: `voxora-launch.mp4` (master, captions burned in), `voxora-launch.srt`,
`voxora-demo.gif` (old README loop; the current one is cut from v3, email and code scenes), `timeline.json`, QA sheets.
