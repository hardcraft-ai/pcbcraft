// SPDX-License-Identifier: Apache-2.0
// PCBCraft's page as the board viewer of the sandbox (pcbcraft.hardcraft.ai): the board is drawn
// as the app draws it, from what the sandbox page around it sends; nothing is changed here.
// Loaded before app.js, in place of the app's backend (as review-board.js is in a review).
(() => {
  const handlers = {};
  const emit = (ev, payload) => (handlers[ev] || []).forEach((fn) => fn({ payload }));
  let scene = null;
  let first;
  const firstScene = new Promise((r) => (first = r));
  const reply = {
    startup_path: () => 'sandbox.kicad_pcb',
    startup_script: () => JSON.stringify({ auto: [] }),
    workspace_place: ({ path }) => JSON.stringify({ inside: true, path }),
    open_board: async () => JSON.stringify(await firstScene),
    board_view: async () => JSON.stringify(scene ?? (await firstScene)),
    // The size the board has: the sandbox page sets it.
    propose_size: async () => {
      const b = (scene ?? (await firstScene)).bbox || [0, 0, 0, 0];
      return JSON.stringify({ width: b[2] - b[0], height: b[3] - b[1] });
    },
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        const f = reply[cmd];
        if (!f) throw new Error('Only for looking at, in the sandbox');
        return f(args || {});
      },
    },
    event: { listen: async (ev, fn) => { (handlers[ev] ||= []).push(fn); return () => {}; } },
    dialog: { open: async () => null },
  };

  // The board alone: the sandbox page has the parameters, the runs and the history.
  document.head.insertAdjacentHTML(
    'beforeend',
    '<style>aside.left,aside.right,#drop,#t_track{display:none!important}body{grid-template-columns:1fr!important}</style>',
  );

  const say = (html) => {
    const st = document.getElementById('status');
    if (st && html) st.innerHTML = html;
  };
  // The routing as it runs: every net drawn as it is laid, taken up or laid anew. The engine is
  // often faster than the eye: what it tells waits in a line and goes on the board over the next
  // pictures, the faster the longer the line. The finished board comes when the line is empty.
  let nets = new Map();
  let line = [];
  let then = null;
  let drawing = false;
  let routing = false;
  const still = matchMedia('(prefers-reduced-motion: reduce)');
  const draw = () => {
    const P = window.pcbcraft;
    const all = [...nets.values()];
    const tracks = all.flatMap((n) => n[0]);
    const vias = all.flatMap((n) => n[1]);
    P.view.setCopper(tracks, vias);
    P.flat.setCopper(tracks, vias);
  };
  let last = 0;
  const step = () => {
    drawing = false;
    // By the clock, not by the picture: a slow screen is not left behind.
    const now = performance.now();
    const ms = Math.min(100, Math.max(8, now - last));
    last = now;
    const n = still.matches || document.hidden ? line.length : Math.min(line.length, Math.ceil((line.length * ms) / 250 + ms / 25));
    for (const [net, t, v] of line.splice(0, n)) {
      if (t.length || v.length) nets.set(net, [t, v]);
      else nets.delete(net);
    }
    if (n) draw();
    if (line.length) next();
    else if (then) {
      const f = then;
      then = null;
      f();
    }
  };
  // A page out of sight gets no pictures: it goes on without them.
  const next = () => {
    if (drawing) return;
    drawing = true;
    if (document.hidden) setTimeout(step, 0);
    else requestAnimationFrame(step);
  };
  const drop = () => {
    line = [];
    then = null;
  };

  let words = '';
  window.addEventListener('message', (e) => {
    // By the address: on iOS 27 a message's source is not the page around, though it comes from there.
    if (e.origin !== location.origin) return;
    const m = e.data || {};
    if (m.type === 'board') {
      words = m.say || '';
      if (!scene) {
        scene = m.scene;
        first(scene);
        return;
      }
      scene = m.scene;
      routing = false;
      // As a finished run: the GPU's candidates go away, the board is shown, the camera kept.
      const show = () => {
        emit('done', scene);
        say(words);
      };
      if (m.after && (line.length || drawing)) then = show;
      else {
        drop();
        show();
      }
    } else if (m.type === 'bricks') {
      window.pcbcraft.view.set('bricks', !!m.on);
      // Drawn anew, the board has the links to make back.
      if (routing) window.pcbcraft.view.setAirwires([]);
    } else if (m.type === 'route_start') {
      drop();
      nets = new Map();
      routing = true;
      // The links to make go: drawn loud beside the first tracks, they would hide them.
      window.pcbcraft.view.setAirwires([]);
      draw();
    } else if (m.type === 'live') {
      line.push(...m.live);
      next();
    } else if (m.type === 'gplace_start') {
      drop();
      emit('gplace_start', m.prob);
    } else if (m.type === 'gplace_look') {
      emit('gplace_look', m.look);
    }
  });

  window.addEventListener('DOMContentLoaded', () => {
    const P = window.pcbcraft;
    if (P?.view) {
      P.view.editable = false;
      // The parts let the tracks under them show: here the routing is the thing to see.
      P.view.bodyOpacity = 0.75;
    }
    if (P?.flat) P.flat.editable = false;
    // The app's word on a board just opened is for its editor: the sandbox's is said instead.
    const st = document.getElementById('status');
    if (st) new MutationObserver(() => /^Board loaded/.test(st.textContent) && say(words)).observe(st, { childList: true, characterData: true, subtree: true });
    window.parent.postMessage({ from: 'board', type: 'ready' }, '*');
  });
})();
