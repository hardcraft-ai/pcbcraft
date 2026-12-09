// SPDX-License-Identifier: Apache-2.0
// PCBCraft's page as the board viewer of a review (pcbcraft review): the board is read from the
// review's own files, nothing can be changed, and what is picked is told to the page around it,
// which shows it on the schematic. Loaded before app.js, in place of the app's backend.
(() => {
  const q = new URLSearchParams(location.search);
  const sceneUrl = new URL(q.get('scene') || '../data/scene.json', location.href);
  let scene = null;
  const text = async () => (scene ??= await (await fetch(sceneUrl)).text());
  const handlers = {};
  const reply = {
    startup_path: () => 'review',
    startup_script: () => JSON.stringify({ auto: [] }),
    workspace_place: ({ path }) => JSON.stringify({ inside: true, path }),
    open_board: text,
    board_view: text,
    // The size the board has: nothing is proposed in a review.
    propose_size: async () => {
      const b = JSON.parse(await text()).bbox || [0, 0, 0, 0];
      return JSON.stringify({ width: b[2] - b[0], height: b[3] - b[1] });
    },
    // Models are in the review beside the scene, named by the path the scene gives them.
    read_model: async ({ path }) => {
      const r = await fetch(new URL(path, sceneUrl));
      if (!r.ok) throw new Error(`${path}: not in this review`);
      return r.text();
    },
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        const f = reply[cmd];
        if (!f) throw new Error('Only for looking at, in a review');
        return f(args || {});
      },
    },
    event: { listen: async (ev, fn) => { (handlers[ev] ||= []).push(fn); return () => {}; } },
    dialog: { open: async () => null },
  };

  // The board alone: no parameters, no run, no history.
  document.head.insertAdjacentHTML(
    'beforeend',
    '<style>aside.left,aside.right,#drop{display:none!important}body{grid-template-columns:1fr!important}</style>',
  );

  // The page around: what is picked here goes there, what is picked on the schematic comes here.
  const framed = window.parent !== window;
  const post = (m) => framed && window.parent.postMessage({ from: 'board', ...m }, '*');
  let quiet = false;
  window.addEventListener('message', (e) => {
    if (e.source !== window.parent || e.data?.type !== 'probe') return;
    const P = window.pcbcraft;
    const b = P?.board?.();
    if (!P?.finder || !b) return;
    const { refs = [], nets: named = [] } = e.data.payload || {};
    const parts = refs.map((r) => b.parts.findIndex((p) => p.ref === r)).filter((k) => k >= 0);
    const nets = [];
    for (const n of named) {
      let k = b.nets.indexOf(n.name ?? n);
      // A net without a name of its own is called otherwise here: found by a pin on it.
      if (k <= 0 && n.ref) {
        const p = b.parts.find((x) => x.ref === n.ref);
        const i = p?.pins ? p.pins.indexOf(String(n.pin)) : -1;
        if (i >= 0) k = p.pads[i][8];
      }
      if (k > 0) nets.push(k);
    }
    quiet = true;
    try {
      P.view.select(-1);
      parts.forEach((k, i) => P.view.select(k, i > 0));
      P.finder.show(parts, nets);
    } finally {
      quiet = false;
    }
  });
  const tell = () => {
    const P = window.pcbcraft;
    const b = P?.board?.();
    if (quiet || !b) return;
    const refs = [...P.view.selection].map((k) => b.parts[k]?.ref).filter(Boolean);
    const nets = [];
    const n = P.view.net?.net;
    if (n) {
      let pin = null;
      for (const p of b.parts) {
        const i = p.pads.findIndex((d) => d[8] === n);
        if (i >= 0) { pin = [p.ref, p.pins ? p.pins[i] : String(i + 1)]; break; }
      }
      nets.push({ name: b.nets[n], ref: pin?.[0], pin: pin?.[1] });
    }
    post({ type: 'probe', refs, nets });
  };
  window.addEventListener('DOMContentLoaded', () => {
    const P = window.pcbcraft;
    if (!P?.view) return;
    P.view.editable = false;
    if (P.flat) P.flat.editable = false;
    const sel = P.view.onSelect;
    P.view.onSelect = (i) => { sel(i); tell(); };
    const net = P.view.onNet;
    P.view.onNet = (hit) => { net(hit); tell(); };
    // The page around waits for the board before it asks to show something on it.
    // window.pcbcraft is made anew once the page is up: asked for each time.
    const ready = setInterval(() => {
      if (!window.pcbcraft?.board?.()) return;
      clearInterval(ready);
      // The app's own word on a board just opened is for its editor: said here for a viewer, once
      // the app has said it.
      const st = document.getElementById('status');
      const hint = 'Drag to turn, scroll to zoom. Click a part or a track: the schematic shows it too. Cmd-F (Ctrl-F) finds a part or a net.';
      const say = () => st && /^Board loaded/.test(st.textContent) && (st.textContent = hint);
      if (st) new MutationObserver(say).observe(st, { childList: true, characterData: true, subtree: true });
      say();
      post({ type: 'ready' });
    }, 300);
  });
})();
