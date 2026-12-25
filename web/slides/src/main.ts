// The page the app shows a note's slides in: in the note's tab, or in a window of its own to
// present them. The app calls the functions of `slides`; the page answers with the
// messages below. It has the page to itself, so a deck's styles need no fence here, as they do in HackDesk.
import mathStyle from 'katex/dist/katex.min.css?inline';
import Reveal from 'reveal.js';
import RevealHighlight from 'reveal.js/plugin/highlight';
import highlightStyle from 'reveal.js/plugin/highlight/monokai.css?inline';
import revealStyle from 'reveal.js/reveal.css?inline';

import { parseSlides, type SlideDeck } from './deck';
import { renderSlides } from './render-slides';
import { loadThemeStyle } from './themes';

/** The slide shown, by its column and its place in the column. */
type Place = { h: number; v: number };

type Shown = { text: string; place: Place; presenting: boolean; fullScreen: boolean };

type Message =
  | { type: 'ready' }
  | { type: 'place'; h: number; v: number }
  | { type: 'open'; url: string }
  /** A key the slides leave to the app. */
  | { type: 'key'; key: string; ctrl: boolean; alt: boolean; shift: boolean; meta: boolean }
  | { type: 'focus' }
  /** The deck's colour, for the space the page leaves while it is hidden. */
  | { type: 'background'; color: number[] }
  | { type: 'title'; title: string }
  | { type: 'toggleFullScreen' }
  | { type: 'close' };

const ESCAPE_KEY = 27;
const F_KEY = 70;
/** The full screen button shows while the pointer moves, then fades so it never sits on a talk. */
const CONTROLS_IDLE_MS = 2000;

const MAXIMIZE = '<path d="M15 3h6v6"/><path d="m21 3-7 7"/><path d="m3 21 7-7"/><path d="M9 21H3v-6"/>';
const MINIMIZE = '<path d="m14 10 7-7"/><path d="M20 10h-6V4"/><path d="m3 21 7-7"/><path d="M4 14h6v6"/>';

/** What reveal.js may not take from the note: the page belongs to the app. */
const FIXED_OPTIONS = {
  hash: false,
  history: false,
  respondToHashChanges: false,
  mouseWheel: false,
  postMessage: false,
  // Its scroll view, which it also turns to in a narrow pane, fails when the slides change.
  view: null,
  scrollActivationWidth: 0,
};

function send(message: Message) {
  (window as unknown as { ipc?: { postMessage(text: string): void } }).ipc?.postMessage(JSON.stringify(message));
}

const highlighter = RevealHighlight();
const style = document.createElement('style');
document.head.append(style);

let presenting = false;
let fullScreen = false;
let deck: SlideDeck | null = null;
let setup = '';
/** The player of the current setup, once it runs. */
let player: { reveal: InstanceType<typeof Reveal>; slides: HTMLElement } | null = null;
let starts = 0;

function draw(slides: HTMLElement, from: SlideDeck) {
  slides.replaceChildren(...renderSlides(from));
  for (const code of slides.querySelectorAll<HTMLElement>('pre code')) {
    code.parentElement?.classList.add('code-wrapper');
    highlighter.highlightBlock(code);
  }
}

/** Shows a note's text: on the slide it is on, or on `place` when the slides start. */
function show(shown: Shown) {
  presenting = shown.presenting;
  setFullScreen(shown.fullScreen);
  if (presenting) button.hidden = false;
  const next = parseSlides(shown.text);
  if (presenting && next.title) send({ type: 'title', title: next.title });
  // Typing changes the slides; a new theme or option needs a new player.
  const nextSetup = JSON.stringify([next.theme, next.options, next.lang]);
  const same = nextSetup === setup;
  deck = next;
  setup = nextSetup;
  if (!same) {
    const place = player?.reveal.getIndices() ?? shown.place;
    start(next, { h: place.h, v: place.v ?? 0 }).catch(fail);
  } else if (player) {
    const { h, v } = player.reveal.getIndices();
    draw(player.slides, next);
    player.reveal.sync();
    player.reveal.slide(h, v);
  }
}

async function start(from: SlideDeck, place: Place) {
  const turn = (starts += 1);
  const css = [revealStyle, await loadThemeStyle(from.theme), highlightStyle, mathStyle].join('\n');
  if (turn !== starts) return;
  player?.reveal.destroy();
  player = null;
  document.querySelector('.reveal, #problem')?.remove();
  style.textContent = css;

  const element = document.createElement('div');
  element.className = 'reveal';
  element.setAttribute('role', 'group');
  element.setAttribute('aria-label', 'Slides');
  if (from.lang) element.lang = from.lang;
  const slides = document.createElement('div');
  slides.className = 'slides';
  element.append(slides);
  document.body.prepend(element);
  draw(slides, from);

  const { keyboard } = from.options;
  const reveal = new Reveal(element, {
    ...from.options,
    ...FIXED_OPTIONS,
    keyboard: {
      ...(typeof keyboard === 'object' ? keyboard : {}),
      // Esc steps back: out of full screen first, then out of the presentation.
      ...(presenting ? { [ESCAPE_KEY]: () => (fullScreen ? toggleFullScreen() : send({ type: 'close' })) } : {}),
      // Full screen is the window's, and only for presenting.
      [F_KEY]: () => (presenting ? toggleFullScreen() : undefined),
    },
  });
  await reveal.initialize();
  if (turn !== starts) return reveal.destroy();
  player = { reveal, slides };
  if (deck && deck !== from) {
    draw(slides, deck);
    reveal.sync();
  }
  reveal.slide(place.h, place.v);
  const color = getComputedStyle(document.body).backgroundColor.match(/[\d.]+/g)?.map(Number);
  if (color) send({ type: 'background', color });
  reveal.on('slidechanged', () => {
    const { h, v } = reveal.getIndices();
    send({ type: 'place', h, v: v ?? 0 });
  });
}

function fail(reason: unknown) {
  const problem = document.createElement('p');
  problem.id = 'problem';
  problem.setAttribute('role', 'alert');
  problem.textContent = reason instanceof Error ? reason.message : 'Could not show this note as slides.';
  document.querySelector('.reveal')?.remove();
  document.body.prepend(problem);
}

const button = document.createElement('button');
button.id = 'full-screen';
button.type = 'button';
button.hidden = true;
button.addEventListener('click', (event) => {
  // A clicked button keeps focus, and Space would press it again instead of moving on a slide.
  if (event.detail > 0) button.blur();
  toggleFullScreen();
});
document.body.append(button);

let idle = 0;
function showControls() {
  button.dataset.shown = '';
  window.clearTimeout(idle);
  idle = window.setTimeout(() => delete button.dataset.shown, CONTROLS_IDLE_MS);
}
window.addEventListener('pointermove', showControls);

/** The window reports full screen only once it has switched. Until then, the state asked for decides what Esc does. */
function toggleFullScreen() {
  setFullScreen(!fullScreen);
  send({ type: 'toggleFullScreen' });
}

function setFullScreen(next: boolean) {
  fullScreen = next;
  const label = next ? 'Exit Full Screen' : 'Full Screen';
  button.setAttribute('aria-label', label);
  button.title = `${label} (F)`;
  button.innerHTML = `<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${next ? MINIMIZE : MAXIMIZE}</svg>`;
}

/** Links open in the browser, and `#id` goes to a slide. Any other would replace this page, so it does nothing. */
window.addEventListener('click', (event) => {
  const link = event.target instanceof Element ? event.target.closest('a') : null;
  if (!link) return;
  const href = link.getAttribute('href') ?? link.getAttribute('xlink:href') ?? '';
  // reveal.js has followed `#/2` already.
  if (event.defaultPrevented) return;
  event.preventDefault();
  if (/^[a-z][a-z\d+.-]*:/i.test(href)) return send({ type: 'open', url: href });
  const slide = href.startsWith('#') ? document.getElementById(href.slice(1).replace(/^\//, ''))?.closest('section') : null;
  if (!player || !slide) return;
  const { h, v } = player.reveal.getIndices(slide);
  player.reveal.slide(h, v);
});
window.addEventListener('submit', event => event.preventDefault());
window.addEventListener('contextmenu', event => event.preventDefault());

/** The app's shortcuts work while the slides have the keyboard; copying is the page's own. */
window.addEventListener('keydown', (event) => {
  const { key, ctrlKey: ctrl, altKey: alt, shiftKey: shift, metaKey: meta } = event;
  if (presenting || !(ctrl || meta) || ['Control', 'Meta', 'Alt', 'Shift'].includes(key)) return;
  if (!shift && !alt && ['c', 'a'].includes(key)) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  send({ type: 'key', key, ctrl, alt, shift, meta });
}, true);
for (const type of ['focus', 'pointerdown']) window.addEventListener(type, () => send({ type: 'focus' }));

/** GPUI's names for keys, and the codes reveal.js knows them by. */
const KEY_CODES: Record<string, number> = {
  escape: 27, space: 32, pageup: 33, pagedown: 34, end: 35, home: 36, left: 37, up: 38, right: 39, down: 40,
};

/** A key that reached the app's window instead of this page, though the slides have the keyboard. */
function press({ key, shift }: { key: string; shift: boolean }) {
  const keyCode = KEY_CODES[key] ?? (key.length === 1 ? key.toUpperCase().charCodeAt(0) : 0);
  document.dispatchEvent(new KeyboardEvent('keydown', { key, keyCode, shiftKey: shift, bubbles: true, cancelable: true }));
}

Object.assign(window, { slides: { show, press, fullScreen: setFullScreen } });
send({ type: 'ready' });
