// SPDX-License-Identifier: Apache-2.0
// PCBCraft in VS Code: the board in a tab beside the code and the AI that works on it. The page is
// PCBCraft's own (app/dist), and the work behind it is the app's too: each tab has a `pcbcraft
// serve` of its own, which the page's commands go to and whose events come back to it. The board is
// drawn again whenever its file is written by somebody else, the AI, KiCad or a hand, and its check
// goes to the Problems panel, where the AI reads it too.

const vscode = require('vscode');
const cp = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');

let diagnostics;
const panels = new Map();

function activate(context) {
  diagnostics = vscode.languages.createDiagnosticCollection('pcbcraft');
  context.subscriptions.push(
    diagnostics,
    vscode.commands.registerCommand('pcbcraft.open', (uri) => open(context, uri)),
    vscode.commands.registerCommand('pcbcraft.check', () => panels.forEach((p) => p.check())),
    vscode.commands.registerCommand('pcbcraft.fault', showFault),
    vscode.commands.registerCommand('pcbcraft.diff', (uri) => showDiff(context, uri)),
    vscode.commands.registerCommand('pcbcraft.diffItem', (a, b) => diffItem(context, a, b)),
    // Open With… on a board file: the board in this editor's own tab.
    vscode.window.registerCustomEditorProvider(
      'pcbcraft.board',
      {
        openCustomDocument: (uri) => ({ uri, dispose() {} }),
        resolveCustomEditor: (doc, panel) => {
          const file = doc.uri.fsPath;
          panels.get(file)?.panel.dispose();
          try {
            panels.set(file, new BoardPanel(context, file, panel));
          } catch (e) {
            vscode.window.showErrorMessage(String(e.message || e));
          }
        },
      },
      { webviewOptions: { retainContextWhenHidden: true } },
    ),
  );
}

function deactivate() {
  panels.forEach((p) => p.dispose());
}

/// The pcbcraft program: as set, or found where it is usually installed.
function program() {
  const set = vscode.workspace.getConfiguration('pcbcraft').get('path');
  if (set) return set;
  const name = process.platform === 'win32' ? 'pcbcraft.exe' : 'pcbcraft';
  const dirs = (process.env.PATH || '').split(path.delimiter).concat([path.join(os.homedir(), '.local', 'bin'), path.join(os.homedir(), '.cargo', 'bin')]);
  for (const d of dirs) {
    const p = path.join(d, name);
    if (d && fs.existsSync(p)) return p;
  }
  throw new Error('pcbcraft was not found: install it (github.com/hardcraft-ai/pcbcraft/releases) or set pcbcraft.path');
}

function run(args) {
  return new Promise((resolve, reject) => {
    let exe;
    try {
      exe = program();
    } catch (e) {
      return reject(e.message);
    }
    cp.execFile(exe, args, { maxBuffer: 1 << 30 }, (err, stdout, stderr) => {
      // check says whether the board is clean by its exit code: its output counts all the same.
      if (err && !stdout) reject((stderr || err.message).trim());
      else resolve(stdout);
    });
  });
}

/// PCBCraft's page: as set, packed with the extension, or the app's beside it in the repository.
function page(context) {
  const set = vscode.workspace.getConfiguration('pcbcraft').get('page');
  const tries = [set, path.join(context.extensionPath, 'media'), path.join(context.extensionPath, '..', 'app', 'dist')];
  const dir = tries.find((d) => d && fs.existsSync(path.join(d, 'index.html')));
  if (!dir) throw new Error("PCBCraft's page was not found: set pcbcraft.page to the app/dist folder");
  return dir;
}

/// The board a command is about: the one clicked, the tab in front, the one open, or one picked.
async function whichBoard(uri) {
  let file = uri?.fsPath || [...panels.values()].find((p) => p.panel.active)?.file || vscode.window.activeTextEditor?.document.uri.fsPath;
  if ((!file || !file.endsWith('.kicad_pcb')) && panels.size === 1) file = [...panels.keys()][0];
  if (!file || !file.endsWith('.kicad_pcb')) {
    const found = await vscode.workspace.findFiles('**/*.kicad_pcb', '**/{node_modules,.git,backups}/**', 50);
    // One board in the folder: that one.
    const pick = found.length === 1 ? { u: found[0] } : await vscode.window.showQuickPick(
      found.map((u) => ({ label: path.basename(u.fsPath), description: vscode.workspace.asRelativePath(u), u })),
      { placeHolder: 'Which board?' },
    );
    if (!pick) return null;
    file = pick.u.fsPath;
  }
  return file;
}

async function open(context, uri) {
  const file = await whichBoard(uri);
  if (!file) return;
  const had = panels.get(file);
  if (had) return had.panel.reveal(vscode.ViewColumn.Beside);
  try {
    panels.set(file, new BoardPanel(context, file));
  } catch (e) {
    vscode.window.showErrorMessage(String(e.message || e));
  }
}

async function showFault() {
  const items = [];
  panels.forEach((p) => p.faults.forEach((f) => items.push({ label: f.kind, description: f.what, detail: `(${f.x.toFixed(2)}, ${f.y.toFixed(2)}) on ${path.basename(p.file)}`, p, f })));
  if (!items.length) return vscode.window.showInformationMessage('PCBCraft: no faults with a place on the open boards.');
  const pick = await vscode.window.showQuickPick(items, { placeHolder: 'Show which fault on the board?', matchOnDescription: true });
  if (pick) pick.p.look(pick.f.x, pick.f.y);
}

function git(dir, args) {
  return new Promise((resolve, reject) => cp.execFile('git', ['-C', dir, ...args], { maxBuffer: 1 << 26 }, (err, out, errs) => (err ? reject((errs || err.message).trim()) : resolve(out))));
}

/// What changed on the board, as a diff of code: each place before and after, the change picked
/// out. Between the last commit and the file as it lies, or what a commit of it changed.
async function showDiff(context, uri) {
  const file = await whichBoard(uri);
  if (!file) return;
  const dir = path.dirname(file);
  let commits;
  try {
    commits = (await git(dir, ['log', '-n', '60', '--format=%h%x09%s%x09%ar', '--', path.basename(file)])).trim().split('\n').filter(Boolean);
  } catch (e) {
    return vscode.window.showErrorMessage(`PCBCraft: ${path.basename(file)} has no git history to compare with: ${e}`);
  }
  const dirty = (await git(dir, ['status', '--porcelain', '--', path.basename(file)]).catch(() => '')).trim() !== '';
  const items = [];
  if (dirty) items.push({ label: '$(edit) Not committed yet', description: 'the last commit → the file as it is', from: 'HEAD', to: 'work' });
  for (const c of commits) {
    const [h, s, when] = c.split('\t');
    items.push({ label: `$(git-commit) ${h}`, description: s, detail: when, from: `${h}~1`, to: h });
  }
  if (!items.length) return vscode.window.showInformationMessage('PCBCraft: the board has no commits to compare.');
  const pick = items.length === 1 ? items[0] : await vscode.window.showQuickPick(items, { placeHolder: `What changed on ${path.basename(file)}: which change?`, matchOnDescription: true });
  if (!pick) return;
  return diffBetween(context, file, pick.from, pick.to);
}

/// The changes of a board from git's own views: a commit in the timeline of the board's file, a
/// commit in the graph of Source Control, or the board among the changes not committed yet.
async function diffItem(context, a, b) {
  // The timeline: (item, uri), the item a commit of the file or its changes not committed.
  if (a && 'ref' in a && b?.fsPath) {
    if (!b.fsPath.endsWith('.kicad_pcb')) return vscode.window.showInformationMessage('PCBCraft: that is no board file.');
    const to = !a.ref || a.ref === '~' ? 'work' : a.ref;
    return diffBetween(context, b.fsPath, a.previousRef || (to === 'work' ? 'HEAD' : `${to}~1`), to);
  }
  // A file among the changes: the last commit against the file as it lies.
  if (a?.resourceUri) return diffBetween(context, a.resourceUri.fsPath, 'HEAD', 'work');
  // The graph: (provider, historyItem), the boards the commit touched.
  if (b?.id && a?.rootUri) {
    const root = a.rootUri.fsPath;
    const files = (await git(root, ['show', '--name-only', '--format=', b.id, '--', '*.kicad_pcb']).catch(() => '')).trim().split('\n').filter(Boolean);
    if (!files.length) return vscode.window.showInformationMessage(`PCBCraft: ${b.id.slice(0, 7)} changed no board.`);
    const f = files.length === 1 ? files[0] : (await vscode.window.showQuickPick(files, { placeHolder: 'Which board?' }));
    if (!f) return;
    const parent = b.parentIds?.[0] || `${b.id}~1`;
    return diffBetween(context, path.join(root, f), parent.slice(0, 12), b.id.slice(0, 12));
  }
  return showDiff(context);
}

async function diffBetween(context, file, from, to) {
  const pick = { from, to };
  const out = path.join(os.tmpdir(), `pcbcraft-diff-${process.pid}-${Date.now()}.html`);
  try {
    await vscode.window.withProgress({ location: vscode.ProgressLocation.Window, title: 'PCBCraft: comparing the board' }, () => run(['diff', file, pick.from, pick.to, '-o', out]));
  } catch (e) {
    return vscode.window.showErrorMessage(`PCBCraft diff: ${e}`);
  }
  const html = fs.readFileSync(out, 'utf8');
  fs.rmSync(out, { force: true });
  const name = pick.to === 'work' ? 'not committed' : pick.to;
  const panel = vscode.window.createWebviewPanel('pcbcraft.diff', `Δ ${path.basename(file, '.kicad_pcb')} ${name}`, vscode.ViewColumn.Active, { enableScripts: true });
  const nonce = Math.random().toString(36).slice(2);
  // A place clicked: the board's tab goes there, opened when it is not.
  const script = `<script nonce="${nonce}">const host=acquireVsCodeApi();document.querySelectorAll('.spot[data-x]').forEach(d=>{d.style.cursor='pointer';d.title='Show this place on the board';d.addEventListener('click',()=>host.postMessage({x:+d.dataset.x,y:+d.dataset.y}))});</script>`;
  const csp = `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; script-src 'nonce-${nonce}'">`;
  panel.webview.html = html.replace('<head>', `<head>${csp}`).replace('</body>', `${script}</body>`);
  panel.webview.onDidReceiveMessage(async (m) => {
    const had = panels.has(file);
    if (!had) await open(context, vscode.Uri.file(file));
    const p = panels.get(file);
    if (p) {
      p.panel.reveal(vscode.ViewColumn.Beside, true);
      // A board just opened is read first.
      setTimeout(() => p.look(m.x, m.y), had ? 0 : 2500);
    }
  });
}

class BoardPanel {
  constructor(context, file, panel) {
    this.file = file;
    this.faults = [];
    const dir = page(context);
    const options = { enableScripts: true, retainContextWhenHidden: true, localResourceRoots: [vscode.Uri.file(dir)] };
    this.panel = panel || vscode.window.createWebviewPanel('pcbcraft', `PCBCraft · ${path.basename(file, '.kicad_pcb')}`, vscode.ViewColumn.Beside, options);
    this.panel.webview.options = options;
    this.panel.webview.html = this.html(dir);
    this.serve();
    this.panel.webview.onDidReceiveMessage((m) => this.receive(m));
    this.panel.onDidDispose(() => this.dispose());
    this.watch();
    this.check();
  }

  /// The app's page, with a backend in place of the one the app gives it.
  html(dir) {
    const w = this.panel.webview;
    const base = w.asWebviewUri(vscode.Uri.file(dir)).toString() + '/';
    const csp = [
      "default-src 'none'",
      `img-src ${w.cspSource} data: blob:`,
      `style-src ${w.cspSource} 'unsafe-inline'`,
      `script-src ${w.cspSource} 'unsafe-inline'`,
      `font-src ${w.cspSource}`,
      `connect-src ${w.cspSource}`,
      'worker-src blob:',
    ].join('; ');
    const shim = `<script>
(() => {
  const host = acquireVsCodeApi();
  const waiting = new Map();
  const handlers = {};
  let next = 1;
  window.addEventListener('message', (e) => {
    const m = e.data;
    if (m.type === 'reply') {
      const w = waiting.get(m.id);
      if (!w) return;
      waiting.delete(m.id);
      if (m.error != null) w.reject(m.error);
      else w.resolve(m.value);
    } else if (m.type === 'event') (handlers[m.event] || []).forEach((f) => f({ payload: m.payload }));
  });
  window.__TAURI__ = {
    core: { invoke: (cmd, args) => new Promise((resolve, reject) => { const id = next++; waiting.set(id, { resolve, reject }); host.postMessage({ type: 'call', id, cmd, args }); }) },
    event: { listen: async (ev, fn) => { (handlers[ev] ||= []).push(fn); return () => {}; } },
    dialog: { open: async () => { host.postMessage({ type: 'call', id: 0, cmd: 'pick' }); return null; } },
  };
})();
</script>`;
    // Here the board alone, without the app's side panels: the bigger work is asked of the AI, the
    // history is git's.
    const tab = '<style>aside.left,aside.right{display:none!important}body{grid-template-columns:1fr!important}</style>';
    const head = `${tab}<base href="${base}"><meta http-equiv="Content-Security-Policy" content="${csp}">${shim}`;
    return fs.readFileSync(path.join(dir, 'index.html'), 'utf8').replace('<head>', `<head>${head}`);
  }

  async receive(m) {
    if (m.type !== 'call') return;
    let value, error;
    try {
      value = await this.answer(m.cmd, m.args || {});
    } catch (e) {
      error = String(e?.message || e);
    }
    if (m.id) this.panel.webview.postMessage({ type: 'reply', id: m.id, value, error });
  }

  /// The tab's own pcbcraft at work: commands in, answers and events out, a JSON object a line.
  serve() {
    this.calls = new Map();
    this.next = 1;
    this.proc = cp.spawn(program(), ['serve', '--here', this.file], { stdio: ['pipe', 'pipe', 'pipe'] });
    this.proc.stdout.setEncoding('utf8');
    let buf = '';
    this.proc.stdout.on('data', (d) => {
      buf += d;
      let i;
      while ((i = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, i);
        buf = buf.slice(i + 1);
        if (line.trim()) this.heard(line);
      }
    });
    this.proc.stderr.setEncoding('utf8');
    this.proc.stderr.on('data', (d) => log().append(d));
    this.proc.on('exit', (code) => {
      this.calls.forEach((w) => w.reject(new Error(`pcbcraft serve ended (${code})`)));
      this.calls.clear();
      this.proc = null;
    });
  }

  heard(line) {
    let m;
    try {
      m = JSON.parse(line);
    } catch {
      return log().appendLine(line);
    }
    if (m.event) return this.emit(m.event, m.payload);
    const w = this.calls.get(m.id);
    if (!w) return;
    this.calls.delete(m.id);
    if (m.error != null) w.reject(new Error(m.error));
    else w.resolve(m.value);
  }

  ask(cmd, args = {}) {
    return new Promise((resolve, reject) => {
      if (!this.proc) return reject(new Error('pcbcraft serve has ended: close the tab and open the board again'));
      const id = this.next++;
      this.calls.set(id, { resolve, reject });
      this.proc.stdin.write(JSON.stringify({ id, cmd, args }) + '\n');
    });
  }

  /// The page's commands: those of the window here, the rest to the tab's pcbcraft.
  async answer(cmd, args) {
    switch (cmd) {
      case 'startup_path':
        return this.file;
      case 'startup_script':
        return JSON.stringify({ auto: [], snapshot: '', view: '', move: '', drag: '', hide: '', pick: '', rip: false, rest: false, undo: '', branch: '', outside: '', quit: false, build: 'VS Code' });
      case 'workspace_place':
        // The board is worked on where it lies, its schematic beside it: nothing is taken anywhere.
        return JSON.stringify({ inside: true, path: args.path || this.file });
      case 'pick':
        return vscode.commands.executeCommand('pcbcraft.open');
      case 'save_png':
        fs.writeFileSync(args.path, Buffer.from(String(args.data).split(',').pop(), 'base64'));
        return null;
      case 'quit':
        return null;
      default:
        return this.ask(cmd, args);
    }
  }

  emit(event, payload) {
    this.panel.webview.postMessage({ type: 'event', event, payload });
  }

  /// Draw the board again when its file is written. The file's time is asked for every second:
  /// events of the file system do not come from every disk, and editors write a new file and
  /// rename it over the old one.
  watch() {
    let timer = null;
    let last = mtime(this.file);
    this.timer = setInterval(() => {
      const now = mtime(this.file);
      if (!now || now === last) return;
      clearTimeout(timer);
      // Once the writing is over: the time stays the same for a moment.
      timer = setTimeout(async () => {
        if (mtime(this.file) !== now) return;
        last = now;
        try {
          // Read again, unless the board in the tab is another file or has changes of its own:
          // then the page asks the person what becomes of the file's.
          const v = JSON.parse(await this.ask('board_view'));
          if (v.file === this.file && !v.dirty) this.emit('reload', await this.ask('open_board', { path: this.file }));
        } catch {
          // No board in the tab yet.
        }
        this.check();
      }, 400);
    }, 1000);
  }

  /// pcbcraft check into the Problems panel: each fault with its place on the board.
  async check() {
    let j;
    try {
      j = JSON.parse(await run(['check', this.file, '--json']));
    } catch (e) {
      diagnostics.set(vscode.Uri.file(this.file), [new vscode.Diagnostic(new vscode.Range(0, 0, 0, 0), `pcbcraft check: ${e}`, vscode.DiagnosticSeverity.Error)]);
      return;
    }
    const at = new vscode.Range(0, 0, 0, 0);
    const list = [];
    this.faults = j.violations || [];
    for (const v of this.faults) {
      const d = new vscode.Diagnostic(at, `${v.kind}: ${v.what} at (${v.x.toFixed(2)}, ${v.y.toFixed(2)}): ${v.actual.toFixed(3)} mm, needs ${v.required.toFixed(3)}`, vscode.DiagnosticSeverity.Error);
      d.source = 'pcbcraft';
      list.push(d);
    }
    for (const u of j.unconnected || []) {
      const d = new vscode.Diagnostic(at, `open: ${u.net} needs ${u.links} more link(s)`, vscode.DiagnosticSeverity.Error);
      d.source = 'pcbcraft';
      list.push(d);
    }
    for (const s of j.fiducials || []) {
      for (const f of s.faults) {
        const d = new vscode.Diagnostic(at, `fiducials, ${s.side}: ${f}`, vscode.DiagnosticSeverity.Information);
        d.source = 'pcbcraft';
        list.push(d);
      }
    }
    diagnostics.set(vscode.Uri.file(this.file), list);
  }

  look(x, y) {
    this.panel.reveal(undefined, true);
    this.emit('look', { x, y });
  }

  dispose() {
    clearInterval(this.timer);
    this.proc?.kill();
    diagnostics.delete(vscode.Uri.file(this.file));
    panels.delete(this.file);
  }
}

function mtime(file) {
  try {
    return fs.statSync(file).mtimeMs;
  } catch {
    return 0;
  }
}

let channel;
function log() {
  channel ||= vscode.window.createOutputChannel('PCBCraft');
  return channel;
}

module.exports = { activate, deactivate };
