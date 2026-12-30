# Promo video

```
npm ci
npm run render
```

Writes `out/moonrise-promo.mp4` (24 s, 1920x1080, 60 fps) and `out/moonrise-poster.png`.

- The orb shader is read from `app/src/app/orb/renderer.ts`.
- Music: synthesised by `render.mjs`, released under CC0.
- Voice-over: `voice/*.wav`, made with Kokoro-82M (Apache-2.0). Script and settings are in `voice/script.txt`. Line start times are `lines` in `render.mjs`.
- The request, steps and answer come from a real run on `qwen3.5:9b` (2026-12-30, about 10 s; sped up in the video).
- Font: the installed Segoe UI Variable, copied into `gen/` at render time and never committed, so rendering needs Windows 11.
