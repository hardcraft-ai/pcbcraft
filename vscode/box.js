// SPDX-License-Identifier: Apache-2.0
// A box for a board, in a tab of its own. A .pc_box file says what was decided about the box (walls,
// room, screws, the openings by the parts they are for); the tab makes the tray and the lid from it
// and from the board (`pcbcraft enclosure BOARD --json`), shows them in 3D round the board, and
// checks them (`pcbcraft enclosure BOARD base.stl lid.stl --process P`) into the Problems panel.
// The file is the truth: what is changed in the tab is written into it as an edit (undo, save and
// git as for any text), and what the AI or a hand writes into it is drawn again at once.

const vscode = require('vscode');
const cp = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');

const boxPanels = new Map();
let diagnostics;
let geometry;

/// The box's own commands and editor. `h` is what the extension shares: run, page, log, program.
function registerBox(context, h) {
  diagnostics = vscode.languages.createDiagnosticCollection('pcbcraft-box');
  context.subscriptions.push(
    diagnostics,
    vscode.commands.registerCommand('pcbcraft.box', (uri) => newBox(context, h, uri)),
    vscode.window.registerCustomEditorProvider(
      'pcbcraft.box',
      {
        resolveCustomTextEditor: (doc, panel) => {
          boxPanels.get(doc.uri.fsPath)?.panel.dispose();
          boxPanels.set(doc.uri.fsPath, new BoxPanel(context, h, doc, panel));
        },
      },
      { webviewOptions: { retainContextWhenHidden: true } },
    ),
  );
}

/// The geometry module, loaded once: it is an ES module, and Manifold with it.
function pcbox(context) {
  geometry ||= (async () => {
    const mod = await import(vscode.Uri.file(path.join(context.extensionPath, 'pcbox.mjs')).toString());
    const M = await mod.manifold([path.join(context.extensionPath, 'media'), context.extensionPath]);
    return { mod, M };
  })();
  return geometry;
}

/// A .pc_box beside the board, named after it, with the openings the board asks for; the one
/// there is opened as it is.
async function newBox(context, h, uri) {
  const board = await h.whichBoard(uri);
  if (!board) return;
  const file = board.replace(/\.kicad_pcb$/, '.pc_box');
  if (!fs.existsSync(file)) {
    let facts;
    try {
      facts = JSON.parse(await h.run(['enclosure', board, '--json']));
    } catch (e) {
      return vscode.window.showErrorMessage(`PCBCraft: pcbcraft enclosure: ${e.message || e}`);
    }
    const { mod } = await pcbox(context);
    const box = { board: path.basename(board), process: 'fdm', openings: mod.proposals(facts) };
    fs.writeFileSync(file, JSON.stringify(box, null, 2) + '\n');
  }
  await vscode.commands.executeCommand('vscode.openWith', vscode.Uri.file(file), 'pcbcraft.box', { viewColumn: vscode.ViewColumn.Beside });
}

class BoxPanel {
  constructor(context, h, doc, panel) {
    this.context = context;
    this.h = h;
    this.doc = doc;
    this.panel = panel;
    this.file = doc.uri.fsPath;
    this.work = path.join(os.tmpdir(), 'pcbcraft-box', Buffer.from(this.file).toString('hex').slice(-32));
    fs.mkdirSync(this.work, { recursive: true });
    const media = path.join(context.extensionPath, 'media');
    const dir = h.page(context);
    panel.webview.options = { enableScripts: true, localResourceRoots: [vscode.Uri.file(context.extensionPath), vscode.Uri.file(dir), vscode.Uri.file(media)] };
    panel.title = `Box · ${path.basename(this.file, '.pc_box')}`;
    panel.webview.html = this.html(dir);
    panel.webview.onDidReceiveMessage((m) => this.receive(m).catch((e) => this.fail(e)));
    const subs = [
      vscode.workspace.onDidChangeTextDocument((e) => {
        if (e.document === doc && e.contentChanges.length) this.later();
      }),
    ];
    panel.onDidDispose(() => {
      subs.forEach((s) => s.dispose());
      this.dispose();
    });
    // The board written by somebody else (pcbcraft, KiCad): its facts again, and the box with them.
    this.timer = setInterval(() => {
      const now = mtime(this.board());
      if (this.boardTime && now && now !== this.boardTime) {
        this.facts = null;
        this.later();
      }
    }, 1500);
  }

  html(dir) {
    const w = this.panel.webview;
    const nonce = Math.random().toString(36).slice(2);
    const uri = (f) => w.asWebviewUri(vscode.Uri.file(f)).toString();
    const ext = this.context.extensionPath;
    const imports = { three: uri(path.join(dir, 'vendor', 'three.module.js')), 'three/orbit': uri(path.join(dir, 'vendor', 'OrbitControls.js')) };
    return `<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src ${w.cspSource} data: blob:; style-src ${w.cspSource} 'unsafe-inline'; script-src ${w.cspSource} 'nonce-${nonce}'">
<link rel="stylesheet" href="${uri(path.join(ext, 'box.css'))}">
<script type="importmap" nonce="${nonce}">${JSON.stringify({ imports })}</script>
<script nonce="${nonce}">window.host = acquireVsCodeApi(); addEventListener('error', (e) => host.postMessage({ type: 'log', text: String(e.message || e.error) + ' ' + (e.filename || '') + ':' + (e.lineno || '') }));</script></head><body>
<aside id="side"></aside><main><canvas id="view"></canvas><div id="views"></div><div id="tip"></div></main>
<script type="module" nonce="${nonce}" src="${uri(path.join(ext, 'boxview.js'))}"></script></body></html>`;
  }

  board() {
    return this.box?.board ? path.resolve(path.dirname(this.file), this.box.board) : null;
  }

  post(m) {
    this.panel.webview.postMessage(m);
  }

  later() {
    clearTimeout(this.soon);
    this.soon = setTimeout(() => this.make().catch((e) => this.fail(e)), 120);
  }

  fail(e) {
    this.h.log().appendLine(`box ${this.file}: ${e?.stack || e}`);
    this.post({ type: 'error', text: String(e?.message || e) });
  }

  async receive(m) {
    if (m.type === 'log') return this.h.log().appendLine(`box page: ${m.text}`);
    if (m.type === 'ready') return this.make();
    if (m.type === 'edit') return this.edit(m.box);
    if (m.type === 'export') return this.export();
    if (m.type === 'slice') return this.slice();
    if (m.type === 'send') return this.send(m.file);
    if (m.type === 'show') return this.showClaude(m);
    if (m.type === 'board') return vscode.commands.executeCommand('pcbcraft.open', vscode.Uri.file(this.board()));
    if (m.type === 'source') return vscode.window.showTextDocument(this.doc, { viewColumn: vscode.ViewColumn.Beside, preview: true });
  }

  /// What the tab changed, into the file as one edit: undo and save as for any text.
  async edit(box) {
    const text = JSON.stringify(box, null, 2) + '\n';
    if (text === this.doc.getText()) return;
    const e = new vscode.WorkspaceEdit();
    e.replace(this.doc.uri, new vscode.Range(0, 0, this.doc.lineCount, 0), text);
    await vscode.workspace.applyEdit(e);
  }

  /// Make the box from the file as it is now, show it, and check it.
  async make() {
    let box;
    try {
      box = JSON.parse(this.doc.getText());
    } catch (e) {
      this.problems([{ line: 0, text: `the file is not JSON: ${e.message}`, level: 'error' }]);
      return this.post({ type: 'error', text: `${path.basename(this.file)} is not JSON: ${e.message}` });
    }
    if (!box.board) return this.post({ type: 'error', text: 'the file does not say its board ("board": "NAME.kicad_pcb")' });
    const boardChanged = this.box?.board !== box.board;
    this.box = box;
    if (!this.facts || boardChanged) {
      this.post({ type: 'busy', text: 'reading the board…' });
      this.boardTime = mtime(this.board());
      this.facts = JSON.parse(await this.h.run(['enclosure', this.board(), '--json']));
    }
    const { mod, M } = await pcbox(this.context);
    const t0 = Date.now();
    const made = mod.make(M, box, this.facts);
    const base = mod.triangles(made.base);
    const lid = mod.triangles(made.lid);
    const volume = { base: made.base.volume() / 1000, lid: made.lid.volume() / 1000 };
    made.base.delete();
    made.lid.delete();
    this.made = { base, lid, mod };
    const ms = Date.now() - t0;
    this.h.log().appendLine(`box ${path.basename(this.file)}: made in ${ms} ms, ${base.tri.length / 3 + lid.tri.length / 3} triangles${made.notes.length ? `; ${made.notes.join('; ')}` : ''}`);
    this.post({ type: 'model', box, facts: this.facts, measures: made.measures, openings: made.openings, notes: made.notes, screws: made.screws, holes: made.holes, texts: made.texts, base, lid, volume, ms, proposals: mod.proposals(this.facts), processes: processes(this.h) });
    // The check, on files of its own outside the person's folder.
    const files = ['base', 'lid'].map((k) => path.join(this.work, `${path.basename(this.file, '.pc_box')}-${k}.stl`));
    fs.writeFileSync(files[0], mod.stl(base, 'base'));
    fs.writeFileSync(files[1], mod.stl(lid, 'lid'));
    const stamp = (this.stamp = (this.stamp || 0) + 1);
    let check;
    try {
      check = JSON.parse(await this.h.run(['enclosure', this.board(), ...files, '--process', made.measures.process, '--json']));
    } catch (e) {
      check = { error: String(e.message || e) };
    }
    if (stamp !== this.stamp) return;
    this.post({ type: 'check', check });
    this.problems(findings(box, made, check, this.doc));
  }

  problems(list) {
    diagnostics.set(
      this.doc.uri,
      list.map((p) => {
        const line = Math.min(p.line || 0, this.doc.lineCount - 1);
        const d = new vscode.Diagnostic(new vscode.Range(line, 0, line, this.doc.lineAt(line).text.length), p.text, { error: 0, warning: 1, info: 2 }[p.level]);
        d.source = 'pcbcraft box';
        return d;
      }),
    );
  }

  /// The two parts beside the file, as they sit on each other when the box is closed (the lid is
  /// turned over for printing). Written only when asked.
  async export() {
    if (!this.made) return;
    const stem = this.file.replace(/\.pc_box$/, '');
    const out = [`${stem}-base.stl`, `${stem}-lid.stl`];
    fs.writeFileSync(out[0], this.made.mod.stl(this.made.base, 'base'));
    fs.writeFileSync(out[1], this.made.mod.stl(this.made.lid, 'lid'));
    vscode.window.showInformationMessage(`PCBCraft: written ${out.map((f) => vscode.workspace.asRelativePath(f)).join(' and ')} (as they sit when the box is closed: turn the lid over to print it)`);
  }

  /// The tray and the lid sliced for the own printer with the printer maker's profiles (skill print,
  /// printjob.py): time, grams, which way each lies and what prints in the air. In the tab's own
  /// folder; nothing beside the person's file until it is sent.
  async slice() {
    if (!this.made) return;
    const stem = path.basename(this.file, '.pc_box');
    const parts = ['base', 'lid'].map((k) => path.join(this.work, `${stem}-${k}.stl`));
    const material = this.box.material || 'PETG';
    this.post({ type: 'sliced', busy: `slicing the tray and the lid in ${material}…` });
    const args = ['--log', this.work, 'slice', ...parts, '--material', material, '--out', this.work, '--json'];
    const printer = vscode.workspace.getConfiguration('pcbcraft').get('printerProfile');
    if (printer) args.push('--printer', printer);
    try {
      const out = await printjob(this.context, args);
      this.post({ type: 'sliced', parts: JSON.parse(out), host: printerHost() });
    } catch (e) {
      this.post({ type: 'sliced', error: String(e.message || e) });
    }
  }

  /// One sliced part to the printer, after the person has said so; started only if they say that too.
  async send(file) {
    const host = printerHost();
    if (!host || !file?.startsWith(this.work)) return;
    const name = path.basename(file);
    const go = await vscode.window.showWarningMessage(`Send ${name} to the printer ${host}?`, { modal: true, detail: 'Upload only: it waits on the printer to be started there. Upload and print: it starts at once; watch the first layer.' }, 'Upload only', 'Upload and print');
    if (!go) return;
    const log = path.dirname(this.file);
    try {
      const out = await printjob(this.context, ['--log', log, 'send', file, '--host', host, ...(go === 'Upload and print' ? ['--start'] : [])]);
      vscode.window.showInformationMessage(`PCBCraft: ${out.trim()}`);
    } catch (e) {
      vscode.window.showErrorMessage(`PCBCraft: ${e.message || e}`);
    }
  }

  /// What the person sees and points at, into the chat with Claude: a note and a picture in the
  /// board's git folder (or the system's temporary folder), nothing left in their work.
  async showClaude(m) {
    const dir0 = path.dirname(this.file);
    const gitdir = await new Promise((resolve) => cp.execFile('git', ['-C', dir0, 'rev-parse', '--absolute-git-dir'], (e, out) => resolve(e ? '' : out.trim())));
    const dir = gitdir ? path.join(gitdir, 'pcbcraft', 'look') : path.join(os.tmpdir(), 'pcbcraft-look');
    fs.mkdirSync(dir, { recursive: true });
    const old = fs.readdirSync(dir).filter((f) => f.startsWith('box-')).sort();
    for (const f of old.slice(0, Math.max(0, old.length - 38))) fs.rmSync(path.join(dir, f), { force: true });
    const stamp = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
    const png = path.join(dir, `box-${stamp}.png`);
    const note = path.join(dir, `box-${stamp}.md`);
    fs.writeFileSync(png, Buffer.from(String(m.png).split(',').pop(), 'base64'));
    const lines = [
      '# Pointed at in the box',
      '',
      `Box: ${this.file} (made from it; change the file and the tab draws it again)`,
      `Board: ${this.board()}`,
      `Picture: ${png} (the box as the person sees it now: ${m.view})`,
      m.part ? `Part picked: ${m.part}` : 'No part picked.',
      m.at ? `Point picked: ${m.at.map((v) => v.toFixed(1)).join(', ')} mm${m.on ? `, on the ${m.on}` : ''}` : '',
      '',
      "Coordinates are the box's frame: x to the right, y away, z up, 0,0,0 the near left corner of the board at its bottom face. The file's form and what each opening means: skill enclosure. The check is in the Problems panel.",
    ];
    fs.writeFileSync(note, lines.filter((l) => l !== '').join('\n') + '\n');
    const uris = [vscode.Uri.file(note), vscode.Uri.file(png)];
    try {
      await vscode.commands.executeCommand('claude-vscode.addToChat', uris[0], uris);
    } catch {
      await vscode.env.clipboard.writeText(`@${note} @${png}`);
      vscode.window.showInformationMessage('PCBCraft: Claude Code was not found; the note and picture are on the clipboard to paste into a chat.');
    }
  }

  dispose() {
    clearInterval(this.timer);
    clearTimeout(this.soon);
    diagnostics.delete(this.doc.uri);
    for (const [k, v] of boxPanels) if (v === this) boxPanels.delete(k);
  }
}

/// The ways of printing pcbcraft knows, for the tab's list: from the engine's makers when the
/// repository is beside, else the ones every pcbcraft has.
function processes() {
  return ['fdm', 'jlc3dp-sla', 'jlc3dp-mjf', 'jlc3dp-sls', 'jlc3dp-fdm'];
}

function printerHost() {
  return vscode.workspace.getConfiguration('pcbcraft').get('printerHost') || '';
}

/// The print skill's script, packed with the extension (or beside it in the repository). Its answer
/// is on stdout even when it says the part is not ready (exit 1); only no answer is a failure.
function printjob(context, args) {
  const script = [path.join(context.extensionPath, 'media', 'skills', 'print', 'printjob.py'), path.join(context.extensionPath, '..', 'skill', 'print', 'printjob.py')].find((f) => fs.existsSync(f));
  if (!script) return Promise.reject(new Error('the print skill is not packed with the extension'));
  return new Promise((resolve, reject) =>
    cp.execFile(process.platform === 'win32' ? 'python' : 'python3', [script, ...args], { maxBuffer: 1 << 24, timeout: 600000 }, (e, out, err) => {
      if (out && out.trim()) return resolve(out);
      reject(new Error((err || '').trim().split('\n').pop() || e?.message || 'no answer'));
    }),
  );
}

/// The check and the making as problems of the file, each on the line it is about.
function findings(box, made, check, doc) {
  const text = doc.getText().split('\n');
  const lineOf = (needle) => Math.max(0, text.findIndex((l) => l.includes(needle)));
  const ofPart = (ref) => (ref ? lineOf(`"${ref}"`) : 0);
  const list = [];
  for (const n of made.notes) list.push({ line: 0, text: n, level: n.includes(': no part') || n.includes(' needs ') ? 'error' : 'warning' });
  const bare = made.screws ? made.holes.filter((h) => !h.used && h.why !== 'not in screw_holes') : [];
  if (bare.length) list.push({ line: lineOf('"screw"'), text: `no ${made.screws.kind} screw through ${bare.map((h) => `${h.ref} (${h.why})`).join(', ')}: name the holes in screw_holes if it is to be otherwise`, level: 'info' });
  if (check.error) return list.concat([{ line: 0, text: `pcbcraft enclosure: ${check.error}`, level: 'error' }]);
  for (const s of check.solids || []) {
    const part = s.file.includes('-lid') ? 'lid' : 'tray';
    if (!s.closed || s.pieces !== 1) list.push({ line: 0, text: `the ${part} is not one closed piece: ${s.open_edges} open edges, ${s.pieces} pieces`, level: 'error' });
    for (const p of s.process || []) list.push({ line: lineOf('"process"'), text: `the ${part}: ${p} (at ${s.thinnest?.at?.join(', ')})`, level: 'warning' });
  }
  for (const c of check.clashes || []) list.push({ line: ofPart(c.what?.split(' ')[0]), text: `${c.certain === false ? 'near' : 'clash'}: ${c.what} in the ${c.mesh?.includes('-lid') ? 'lid' : 'tray'} at ${(c.at || []).join(', ')}`, level: c.certain === false ? 'info' : 'error' });
  const asked = new Set((box.openings || []).flatMap((o) => o.parts || (o.part ? [o.part] : [])));
  for (const w of check.ways || []) {
    if (w.open) continue;
    const why = `behind ${w.material} mm of material${w.begins != null ? ` ${w.begins} mm from it` : ''}`;
    if (asked.has(w.ref)) list.push({ line: ofPart(w.ref), text: `${w.ref}: its opening does not let it out ${w.towards}: ${why}`, level: 'warning' });
    else list.push({ line: 0, text: `${w.ref} (${w.kind}) has no way out ${w.towards}: ${why}. Add an opening if it is to be reached`, level: 'info' });
  }
  return list;
}

function mtime(file) {
  try {
    return fs.statSync(file).mtimeMs;
  } catch {
    return 0;
  }
}

module.exports = { registerBox };
