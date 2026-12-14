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
  let words = '';
  window.addEventListener('message', (e) => {
    if (e.source !== window.parent) return;
    const m = e.data || {};
    if (m.type === 'board') {
      words = m.say || '';
      if (!scene) {
        scene = m.scene;
        first(scene);
        return;
      }
      scene = m.scene;
      // As a finished run: the GPU's candidates go away, the board is shown, the camera kept.
      emit('done', scene);
      say(words);
    } else if (m.type === 'gplace_start') {
      emit('gplace_start', m.prob);
    } else if (m.type === 'gplace_look') {
      emit('gplace_look', m.look);
    }
  });

  window.addEventListener('DOMContentLoaded', () => {
    const P = window.pcbcraft;
    if (P?.view) P.view.editable = false;
    if (P?.flat) P.flat.editable = false;
    // The app's word on a board just opened is for its editor: the sandbox's is said instead.
    const st = document.getElementById('status');
    if (st) new MutationObserver(() => /^Board loaded/.test(st.textContent) && say(words)).observe(st, { childList: true, characterData: true, subtree: true });
    window.parent.postMessage({ from: 'board', type: 'ready' }, '*');
  });
})();
