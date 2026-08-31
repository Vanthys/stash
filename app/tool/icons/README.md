# Icon generator

Regenerates the Windows `.ico`, the Linux window icon, and the Android launcher icons (legacy mipmaps + adaptive icon) from [`app/assets/favicon.svg`](../../assets/favicon.svg)
```sh
just gen-icons
```

(or, from this directory: `npm install && npm run generate`)

See [`generate.js`](generate.js)'s module doc for what it does and, more importantly, its assumptions about the SVG's structure this is currently *semi*-repeatable: safe for recoloring/reshaping edits to `favicon.svg`, but a restructured file will need the script itself touched up.