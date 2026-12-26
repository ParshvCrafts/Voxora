# Launch film v3: "Your voice is the light" (2026-12-25)

LinkedIn launch, 4:5 and 16:9, 73 s, 60 fps, cut to a 122 BPM track. Works muted.
Viewer: students, developers and anyone who types all day.

**Claim:** hold a key, talk messily, and clean text lands in the app you are using, all on your PC.
Rejected: "local Whisper app" (jargon), "faster than typing" (needs a measured study).

**Idea:** one glowing voice line runs through the film. It bursts out of a key press, feeds every
app in that app's colour, curls into a closed loop when we ask where your voice goes, and becomes
the five bars of the logo. Fly *through* things; never fade between slides.

## Why v2 failed
Screenshots too small to read, half-empty left-aligned frames, static cards on hard cuts, a "3x"
chip nobody needed, two examples, no sound.

## Claims inventory
| On screen | Source |
|---|---|
| All spoken lines and pasted results (prompt, email, math, code) | `speech3/audio-run.md`: synthesized speech -> Whisper -> Voxora pipeline, 2026-12-25. UI recreated, output real |
| HUD (pill, red dot, bars; live words in the card above the pill, D21) | rebuilt from `src/overlay.tsx` and `src/styles/overlay.css`, card text enlarged to read on a phone |
| Hold Right Alt | README |
| ~1 s from key up to text | BENCHMARKS section 2: 0.45 to 1.24 s, short dictations |
| 341 of 342 facts kept | BENCHMARKS, long set, reference text |
| No cloud, no account, no (word) limits, no subscription, MIT, Windows + macOS beta | README, LICENSE |

## Pace and sound (second cut, owner feedback: the 44 s cut felt rushed)
- Shots are written in story beats `b`. `clock` in `film/public/showcase.json` maps them to film beats, so holds
  stretch without touching a scene. `export-showcase-timeline.mjs` fails if any text is up for less than
  0.3 s + words / 5 per second (6 for spoken lines). End card text is still for about 10 s.
- Music: bass thins while someone speaks and returns when the clean text lands; the question is muffled;
  "Nowhere." is a second drop. Effects are tuned to the track (A minor). -16 LUFS.

## Shot list (b = story beat; the drop is b10)
| b | Shot | Camera and motion | Words |
|---|---|---|---|
| 0-3.5 | Speed | words slam in, streaks rush past | You think fast. |
| 3.5-7 | Drag | letters typed one by one, everything slows | You type slow |
| 7-10 | Key | giant keycap, push in, press lands on the drop | Hold one key. |
| 10-14 | Burst | shockwave, voice line explodes, fly through the words | Just talk. |
| 14-21 | Messy | live words pour in over the HUD | Say it messy. |
| 21-24.5 | Edit | fillers and the retracted idea are struck and fall away | |
| 24.5-29 | Clean | surviving words fly into a prompt box, send button swallows the frame | Get it clean. |
| 29-37 | Email | tilted card, text lands at once, push to "Thursday" | Write emails. |
| 37-46 | Math | spoken words -> LaTeX -> giant formula, fly through it | Speak math. |
| 46-52 | Code | coral field, "underscore" and "slash" in the caption card paste as symbols | Talk code. |
| 52-58 | Apps | icons stream past the camera | Works in any app. |
| 58-62 | Question | music ducks, lone line | Where does your voice go? |
| 62-68 | Answer | line closes into a loop | Nowhere. No cloud. No account. No limits. |
| 68-77 | Proof | three full-colour number hits | ~1 s, 341/342, $0 |
| 77-90 | End | loop becomes the logo, cursor clicks the star | Voxora, Star on GitHub, URL |
