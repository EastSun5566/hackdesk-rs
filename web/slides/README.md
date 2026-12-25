# The slides page

The page that shows a note as slides: reveal.js, with what turns a HackMD note into its slides. The
app has it built in as `assets/slides.html` and shows it in the system's web view.

- `src/deck.ts`, `src/render-slides.ts`, `src/themes.ts` and `src/front-matter.ts` are HackDesk's own
  files, where their tests are. Keep them the same as there.
- `src/main.ts` is the page: it plays the slides and talks to the app (`src/slides.rs`).

After a change, build the page again and commit the result:

```sh
npm ci && npm run build
```
