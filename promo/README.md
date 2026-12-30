# Promo video

```
npm ci
npm run render
```

Writes `out/moonrise-promo.mp4` (17 s, 1920x1080, 60 fps) and `out/moonrise-poster.png`.

- The download link is `DOWNLOAD_LINK` in `index.html`.
- The orb shader is read from `app/src/app/orb/renderer.ts`.
- Audio: a tone synthesised by `render.mjs`, released under CC0.
- Font: the installed Segoe UI Variable, copied into `gen/` at render time and never committed, so rendering needs Windows 11.
