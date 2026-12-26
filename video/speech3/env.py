"""Loudness envelope (60 per second, 0..1) of each demo line: drives the voice line and HUD bars."""
import json, pathlib, wave, numpy as np
here = pathlib.Path(__file__).parent; out = {}
for f in sorted((here / "out16").glob("*.wav")):
    w = wave.open(str(f)); x = np.frombuffer(w.readframes(w.getnframes()), np.int16) / 32768; n = w.getframerate() // 60
    r = np.sqrt((x[: len(x) // n * n].reshape(-1, n) ** 2).mean(1)); out[f.stem] = [round(float(v), 3) for v in np.clip(r / np.percentile(r, 97), 0, 1)]
json.dump(out, open(here.parent / "film/public/env.json", "w"))
print({k: len(v) for k, v in out.items()})
