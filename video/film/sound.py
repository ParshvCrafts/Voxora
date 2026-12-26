"""Soundtrack for launch film v3: licensed track re-cut to the story, plus effects tuned to its key (A minor).
The score follows the product: bass thins while someone speaks and returns when the clean text lands; the
question is muffled and "Nowhere." gets the drop a second time.  python sound.py <house-vibez.mp3>  ->  public/audio/showcase.wav"""
import json, pathlib, subprocess, sys, wave
import numpy as np
SR = 48000; here = pathlib.Path(__file__).parent; plan = json.load(open(here / "public/showcase.json"))
BEAT = 60 / plan["bpm"]; N = int(plan["beats"] * BEAT * SR); DROP = 62.99  # s, measured in the track
F = lambda b: float(np.interp(b, *zip(*plan["clock"])))                     # story beat -> film beat
def take(src, beats): return np.frombuffer(subprocess.run(["ffmpeg", "-v", "error", "-ss", f"{src:.4f}", "-t", f"{beats * BEAT + .1}", "-i", sys.argv[1], "-ac", "2", "-ar", str(SR), "-f", "f32le", "-"], capture_output=True, check=True).stdout, np.float32).reshape(-1, 2).astype(float)
D1, Q, D2 = F(10), F(58), F(62)                                             # drop, question, second drop
assert (Q - D1) % 8 == 0 and (D2 - Q) == 8, "splices must sit on 8-beat phrases"
bt = np.arange(N) / SR / BEAT; music = np.zeros((N, 2)); xf = .04 / BEAT
for start, end, src in ((0, Q + xf, DROP - D1 * BEAT), (Q, plan["beats"], DROP - (D2 - Q) * BEAT)):
    a = take(src, end - start); i = int(start * BEAT * SR); a = a[: N - i]
    music[i:i + len(a)] += a * np.interp(bt[i:i + len(a)], [start - 1e-6, start + xf, end - xf, end], [float(start == 0), 1, 1, 0])[:, None]
def lowpass(x, hz):
    S = np.fft.rfft(x, axis=0); f = np.fft.rfftfreq(len(x), 1 / SR); return np.fft.irfft(S / (1 + (f / hz) ** 4)[:, None], n=len(x), axis=0)
def env(*pts): return np.interp(bt, *zip(*pts))[:, None]
bass = lowpass(music, 170)
listen = np.max([env((a, 0), (a + 1, 1), (z - .15, 1), (z, 0)) for a, z in ((F(14.2), 31), (F(29.8), F(32.8)), (F(37.8), 70), (F(46.6), F(49.2)))], axis=0)
music -= bass * listen * .8                                                 # speaking: bass thins, returns on the paste
ask = env((Q - .4, 0), (Q + .3, 1), (D2 - .05, 1), (D2, 0))
music = music * (1 - ask) + lowpass(music, 380) * ask * .95                 # muffled while we ask the question
music = music * .8 + lowpass(music, 6500) * .2                              # a little less sizzle: it is background
B = plan["beats"]; music *= env((0, 0), (.4, .8), (D1 - .4, .9), (D1 - .1, .15), (D1, 1), (F(82.6), 1), (F(82.6) + 4, .8), (B - 9, .8), (B, 0))
rng = np.random.default_rng(3); fx = np.zeros((N + SR * 3, 2))
def put(b, s, g=1.0, pan=0.0):
    i = max(0, int(b * BEAT * SR)); s = s[: len(fx) - i]; fx[i:i + len(s)] += np.stack([s * (1 - max(0, pan)), s * (1 + min(0, pan))], 1) * g
t = lambda d: np.arange(int(d * SR)) / SR
def band(x, lo, hi): F = np.fft.rfft(x); f = np.fft.rfftfreq(len(x), 1 / SR); return np.fft.irfft(F * np.exp(-((np.log2(np.maximum(f, 1)) - np.log2((lo * hi) ** .5)) / np.log2(hi / lo)) ** 2 * 2), n=len(x))
def whoosh(d=.5, lo=300, hi=5000, peak=.7): x = t(d) / d; e = np.where(x < peak, (x / peak) ** 2.5, ((1 - x) / (1 - peak)) ** 1.5); return band(rng.normal(size=len(x)), lo, hi) * e * 1.6
def click(f=1900): x = t(.05); return (np.sin(2 * np.pi * f * x) * .4 + rng.normal(size=len(x)) * .5) * np.exp(-x * 160)
def thock(): x = t(.22); return np.sin(2 * np.pi * (95 * x + 5 * np.exp(-x * 40))) * np.exp(-x * 22) + rng.normal(size=len(x)) * np.exp(-x * 190) * .6
def boom(): x = t(1.6); return np.sin(2 * np.pi * (41.2 * x - 4.5 * np.exp(-x * 14))) * np.exp(-x * 2.6)
def pop(f=520): x = t(.12); return np.sin(2 * np.pi * (f * x + 14 * x ** 2 * f / 40)) * np.exp(-x * 38)
def chime(fs=(880, 1318.5, 1760)): x = t(1.4); return sum(np.sin(2 * np.pi * f * x) * np.exp(-x * (3.5 + i)) for i, f in enumerate(fs)) / 3
def lead(b, s): return b - len(s) * .7 / SR / BEAT                                   # whoosh peaks on the cut
W = lambda b, *a, g=.5: (lambda w: put(lead(F(b), w), w, g))(whoosh(*a))         # whoosh whose peak lands on a story beat
penta = [440 * 2 ** ((n + 12 * o) / 12) for o in (0, 1) for n in (0, 3, 5, 7, 10)]
put(.35, whoosh(.3), .5)
for b in (4.1, 4.75, 5.4, 6.05): put(F(b), thock(), .5); put(F(b), click(), .35)
for b, g in ((3.5, .5), (7, .5), (14, .6), (37, .55), (46, .55), (52, .5)): W(b, .55, g=g)
put(D1 - .1, thock(), 1.1); put(D1, boom(), 1.0); put(D2, boom(), .9)
for i in range(3): put(F(21.2 + i * .55), whoosh(.18, 1500, 8000, .4), .45, (-.5, .5, 0)[i])
W(24.6, .5, 400, 3500, g=.45); put(31, chime((880, 1318.5, 1760)), .14)
put(F(27.6), click(1500), .8); W(28.6, .7, g=.65)
for b in (32.8, 41.4, 49.2): put(F(b), pop(659.3), .5); put(F(b) + .06, chime((1046.5, 1568, 2093)), .16)
W(42.6, .6, 200, 2500, g=.5)
for i in range(16): put(F(51.8) + i * .07, pop(penta[i % 10] * (1 + i // 10)), .16, (i % 3 - 1) * .6)
for b in (67.8, 71, 74): W(b + .1, .35, g=.55); put(F(b) + .15, boom()[: SR // 2] * np.linspace(1, 0, SR // 2), .5)
for i in range(5): put(F(77.35 + i * .1), pop(440 * 2 ** ([0, 3, 7, 10, 12][i] / 12)), .4)
put(F(82.6), click(1500), .9); put(F(82.6) + .05, chime(), .45)
mix = music * .62 + fx[:N] * .5; mix *= .8 / np.abs(mix).max()
out = here / "public/audio"; out.mkdir(exist_ok=True); raw = out / "mix.wav"
with wave.open(str(raw), "wb") as f: f.setnchannels(2); f.setsampwidth(2); f.setframerate(SR); f.writeframes((mix * 32767).astype(np.int16).tobytes())
m = subprocess.run(["ffmpeg", "-hide_banner", "-i", str(raw), "-af", "loudnorm=I=-16:TP=-2.5:LRA=11:print_format=json", "-f", "null", "-"], capture_output=True, text=True).stderr
j = json.loads(m[m.rindex("{"):m.rindex("}") + 1])
subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", str(raw), "-af", f"loudnorm=I=-16:TP=-2.5:LRA=11:measured_I={j['input_i']}:measured_TP={j['input_tp']}:measured_LRA={j['input_lra']}:measured_thresh={j['input_thresh']}:offset={j['target_offset']}:linear=true", "-ar", str(SR), str(out / "showcase.wav")], check=True)
raw.unlink(); print("ok", N / SR, j["input_i"], j["input_tp"])
