# Promo video

```
npm ci
npm run render
```

Writes `out/moonrise-promo.mp4` (63 s, 1920x1080, 60 fps) and `out/moonrise-poster.png`.

- The orb shader is read from `app/src/app/orb/renderer.ts`.
- Music: synthesised by `render.mjs`, released under CC0.
- Voice-over: `voice/*.wav`, made with Kokoro-82M (Apache-2.0). Script and settings are in `voice/script.txt`. Line start times are `lines` in `render.mjs`.
- Requests, steps and answers come from real runs on `qwen3.5:9b` (2026-12-30), sent to the engine as text. Request voices are synthetic, and parts marked "Sped up" took 6 to 27 s.

## Scenes

| Time (s) | Scene |
|---|---|
| 0 to 3 | Hook |
| 3 to 12 | Wake name and request |
| 12 to 17 | Multi-step lookups |
| 17 to 23.5 | Answer |
| 23.5 to 32 | Local LLM pipeline |
| 32 to 42 | Dates and times, offline |
| 42 to 51.5 | Sourced lookup |
| 51.5 to 58 | Banking refusal |
| 58 to 63 | Closing frame |

- Font: the installed Segoe UI Variable, copied into `gen/` at render time and never committed, so rendering needs Windows 11.
