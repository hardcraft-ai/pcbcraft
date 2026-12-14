// pcbcraft's engine in a worker of its own, so that the page stays alive while it routes.
// The page posts {id, req}; the worker answers {id, ans} and, on the way, {id, progress}.
let ex = null;
let current = 0;

const ready = (async () => {
  const imports = {
    env: {
      pcbcraft_now_ms: () => performance.now(),
      pcbcraft_progress: (ptr, len) => {
        const text = new TextDecoder().decode(new Uint8Array(ex.memory.buffer, ptr, len));
        postMessage({ id: current, progress: JSON.parse(text) });
      },
    },
  };
  const res = await fetch(new URL('pcbcraft.wasm', self.location.href));
  const { instance } = WebAssembly.instantiateStreaming
    ? await WebAssembly.instantiateStreaming(res, imports).catch(async () => WebAssembly.instantiate(await (await fetch(new URL('pcbcraft.wasm', self.location.href))).arrayBuffer(), imports))
    : await WebAssembly.instantiate(await res.arrayBuffer(), imports);
  ex = instance.exports;
})();

onmessage = async (e) => {
  const { id, req } = e.data;
  try {
    await ready;
    current = id;
    const bytes = new TextEncoder().encode(JSON.stringify(req));
    const ptr = ex.pcbcraft_alloc(bytes.length);
    new Uint8Array(ex.memory.buffer, ptr, bytes.length).set(bytes);
    ex.pcbcraft_call(ptr, bytes.length);
    const out = new Uint8Array(ex.memory.buffer, ex.pcbcraft_answer_ptr(), ex.pcbcraft_answer_len());
    postMessage({ id, ans: JSON.parse(new TextDecoder().decode(out)) });
  } catch (err) {
    // A fault of the engine ends its instance: a new worker is made by the page.
    postMessage({ id, ans: { ok: false, error: String(err && err.message || err), fatal: true } });
  }
};
