// SPDX-License-Identifier: Apache-2.0
// PCBCraft in VS Code: the board in a tab beside the code and the AI that works on it. The page is
// PCBCraft's own (app/dist); here it is given a backend that asks the pcbcraft program, and it is
// drawn again whenever the board file is written, by the AI, by KiCad or by hand. The board's check
// goes to the Problems panel, where the AI reads it too.
//
// This first take shows the board; it does not change it. Changes are made with the pcbcraft
// command, in the terminal or by the AI, and the tab follows.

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

async function open(context, uri) {
  let file = uri?.fsPath || vscode.window.activeTextEditor?.document.uri.fsPath;
  if (!file || !file.endsWith('.kicad_pcb')) {
    const found = await vscode.workspace.findFiles('**/*.kicad_pcb', '**/{node_modules,.git,backups}/**', 50);
    const pick = await vscode.window.showQuickPick(
      found.map((u) => ({ label: path.basename(u.fsPath), description: vscode.workspace.asRelativePath(u), u })),
      { placeHolder: 'Which board?' },
    );
    if (!pick) return;
    file = pick.u.fsPath;
  }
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

class BoardPanel {
  constructor(context, file, panel) {
    this.file = file;
    this.faults = [];
    const dir = page(context);
    const options = { enableScripts: true, retainContextWhenHidden: true, localResourceRoots: [vscode.Uri.file(dir)] };
    this.panel = panel || vscode.window.createWebviewPanel('pcbcraft', `PCBCraft · ${path.basename(file, '.kicad_pcb')}`, vscode.ViewColumn.Beside, options);
    this.panel.webview.options = options;
    this.panel.webview.html = this.html(dir);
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
    const head = `<base href="${base}"><meta http-equiv="Content-Security-Policy" content="${csp}">${shim}`;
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

  async answer(cmd, args) {
    switch (cmd) {
      case 'startup_path':
        return this.file;
      case 'startup_script':
        return JSON.stringify({ auto: [], snapshot: '', view: '', move: '', drag: '', hide: '', pick: '', rip: false, rest: false, undo: '', branch: '', outside: '', quit: false, build: 'VS Code' });
      case 'workspace_place':
        return JSON.stringify({ inside: true, path: this.file });
      case 'open_board':
      case 'board_view':
        this.scene = await run(['scene', this.file, '--view']);
        return this.scene;
      case 'propose_size': {
        // The page asks what size to place the parts in: here, the board as it is.
        const b = this.scene ? JSON.parse(this.scene).bbox : [0, 0, 0, 0];
        return JSON.stringify({ width: +(b[2] - b[0]).toFixed(2), height: +(b[3] - b[1]).toFixed(2) });
      }
      case 'memory':
        return '{}';
      case 'outside_change':
        // The tab follows the file by itself.
        return 'null';
      case 'read_model':
        return readModel(this.file, args.path);
      case 'open_in_kicad':
        return vscode.env.openExternal(vscode.Uri.file(this.file)).then(() => 'null');
      case 'pick':
        return vscode.commands.executeCommand('pcbcraft.open');
      default:
        throw new Error('Here the board is shown, not changed: change it with the pcbcraft command (in the terminal, or ask your AI), and this tab follows the file.');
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
          this.scene = await run(['scene', this.file, '--view']);
          this.emit('reload', this.scene);
        } catch (e) {
          this.emit('done', JSON.stringify({ error: String(e) }));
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

/// A footprint's 3D model as VRML text, from the project or KiCad's libraries, as the app reads it.
function readModel(board, spec) {
  const project = path.dirname(board);
  const libs = [process.env.KICAD10_3DMODEL_DIR, process.env.KICAD9_3DMODEL_DIR, process.env.KICAD8_3DMODEL_DIR, process.env.KISYS3DMOD, '/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels', '/usr/share/kicad/3dmodels'].find(
    (d) => d && fs.existsSync(d),
  );
  let file = spec.replace(/\$\{([^}]+)\}/g, (_, v) => {
    if (v === 'KIPRJMOD') return project;
    if (v.endsWith('3DMODEL_DIR') || v === 'KISYS3DMOD') {
      if (!libs) throw new Error("KiCad's 3D model libraries are not installed");
      return libs;
    }
    return process.env[v] || '';
  });
  if (!path.isAbsolute(file)) file = path.join(project, file);
  // Only model files are handed to the page, whatever a board file asks for.
  file = file.replace(/\.[^./\\]+$/, '') + '.wrl';
  return fs.readFileSync(file, 'utf8');
}

module.exports = { activate, deactivate };
