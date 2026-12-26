## Summary

- Cases: **4/4 passed** key-fact checks (1 runs each; quality judged on run 1)
- Exact match with the ideal output: **0/4** (whitespace-insensitive)
- Input: synthesized speech → whisper-server; rewrite LLM: on
- Mean ASR WER: **16.9%**
- Paths: 2 LLM, 0 guard/timeout fallbacks, 2 fast/deterministic

| Stage | P50 | P95 | n |
|---|---|---|---|
| ASR (whisper-server) | 252 ms | 277 ms | 4 |
| Rewrite via LLM | 618 ms | 618 ms | 2 |
| Rewrite fast path | 0 ms | 0 ms | 2 |
| ASR + rewrite | 845 ms | 895 ms | 4 |

## Cases

| | Exact | Case | Path | WER | Output | Note |
|---|---|---|---|---|---|---|
| ✅ | ≠ | `p1` demo | llm | 0% | Build a landing page for my bakery that feels warm and cozy. | ASR: Hey, um, build me a landing page for my coffee shop, actually no, my bakery, and uh, make it feel warm and cozy. |
| ✅ | ≠ | `e1` demo | llm | 14% | Hi Sarah, can we move our call to Thursday at 3:00 p.m.? I'll send the slides tonight. | ASR: Hi, Sarah, um, can we move our call to Tuesday, actually no, Thursday at 3:00 p.m.? I'll, uh, send the slides tonight. |
| ✅ | ≠ | `m1` demo | fast | 0% | \int_{-\infty}^{\infty} e^{-x^2} \, dx = \sqrt{\pi} | ASR: The integral from negative infinity to infinity of e to the negative x squared dx equals square root of pi. |
| ✅ | ≠ | `k6` demo | fast | 54% | Add type hints to load_config in src/utils.py. |  |

## Said and pasted

### `p1` (23 words said, 12 pasted)

**Said**

> Hey, um, build me a landing page for my coffee shop, actually no, my bakery, and uh, make it feel warm and cozy.

**Pasted**

> Build a landing page for my bakery that feels warm and cozy.

### `e1` (22 words said, 17 pasted)

**Said**

> Hi, Sarah, um, can we move our call to Tuesday, actually no, Thursday at 3:00 p.m.? I'll, uh, send the slides tonight.

**Pasted**

> Hi Sarah, can we move our call to Thursday at 3:00 p.m.? I'll send the slides tonight.

### `m1` (20 words said, 4 pasted)

**Said**

> The integral from negative infinity to infinity of e to the negative x squared dx equals square root of pi.

**Pasted**

> \int_{-\infty}^{\infty} e^{-x^2} \, dx = \sqrt{\pi}

### `k6` (7 words said, 7 pasted)

**Said**

> Add type hints to load_config in src/utils.py.

**Pasted**

> Add type hints to load_config in src/utils.py.
