"""Demo lines for launch film v3: writes cases.json (bench_eval) and script.json (tts.py)."""
import json, pathlib
here = pathlib.Path(__file__).parent
L = [
 ("p1", "technical", "Hey, um, build me a landing page for my coffee shop, actually no, my bakery, and, uh, make it feel warm and cozy."),
 ("e1", "professional", "Hi Sarah, um, can we move our call to Tuesday, actually no, Thursday at 3 PM? I'll, uh, send the slides tonight."),
 ("m1", "math", "The integral from negative infinity to infinity of e to the negative x squared dx equals square root of pi."),
 ("k6", "technical", "Add type hints to load underscore config in src slash utils dot py."),
]
json.dump([{"id": i, "category": "demo", "mode": m, "spoken": s, "target": s} for i, m, s in L], open(here / "cases.json", "w"), indent=1)
json.dump({"scenes": [{"id": i, "text": s} for i, _, s in L]}, open(here / "script.json", "w"), indent=1)
