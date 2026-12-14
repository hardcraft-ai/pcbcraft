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
const { registerBox } = require('./box');
const install = require('./install');

let diagnostics;
// The extension's own context, for what is asked from places that are not handed it.
let ours;
const panels = new Map();
// Schematic tabs, by the file opened.
const schPanels = new Map();
// Bills of materials, by the board.
const bomPanels = new Map();
const variantPanels = new Map();

function activate(context) {
  diagnostics = vscode.languages.createDiagnosticCollection('pcbcraft');
  ours = context;
  startup(context).catch((e) => log().appendLine(`startup: ${e}`));
  skills(context, false).catch((e) => log().appendLine(`skills: ${e}`));
  registerBox(context, { run, page, log, whichBoard });
  context.subscriptions.push(
    diagnostics,
    vscode.commands.registerCommand('pcbcraft.open', (uri) => open(context, uri)),
    vscode.commands.registerCommand('pcbcraft.check', () => panels.forEach((p) => p.check())),
    vscode.commands.registerCommand('pcbcraft.fault', showFault),
    vscode.commands.registerCommand('pcbcraft.gpuPlace', gpuPlace),
    vscode.commands.registerCommand('pcbcraft.diff', (uri) => showDiff(context, uri)),
    vscode.commands.registerCommand('pcbcraft.diffItem', (a, b) => diffItem(context, a, b)),
    vscode.commands.registerCommand('pcbcraft.skills', () => skills(context, true)),
    vscode.commands.registerCommand('pcbcraft.install', () => fetchProgram(context, true)),
    vscode.commands.registerCommand('pcbcraft.schematic', (uri) => openSchematic(context, uri?.fsPath)),
    vscode.commands.registerCommand('pcbcraft.bom', async (uri) => {
      const file = await whichBoard(uri);
      if (file) await vscode.commands.executeCommand('vscode.openWith', vscode.Uri.file(file), 'pcbcraft.bom', { viewColumn: vscode.ViewColumn.Beside });
    }),
    vscode.commands.registerCommand('pcbcraft.variants', async (uri) => {
      const file = await whichBoard(uri);
      if (file) await vscode.commands.executeCommand('vscode.openWith', vscode.Uri.file(file), 'pcbcraft.variants', { viewColumn: vscode.ViewColumn.Beside });
    }),
    // Open With… on a board file: which parts each assembly variant fits, ticked in a table.
    vscode.window.registerCustomEditorProvider(
      'pcbcraft.variants',
      {
        openCustomDocument: (uri) => ({ uri, dispose() {} }),
        resolveCustomEditor: (doc, panel) => {
          const file = doc.uri.fsPath;
          variantPanels.get(file)?.panel.dispose();
          variantPanels.set(file, new VariantPanel(context, file, panel));
        },
      },
      { webviewOptions: { retainContextWhenHidden: true } },
    ),
    // Open With… on a board file: its bill of materials as a view of its own.
    vscode.window.registerCustomEditorProvider(
      'pcbcraft.bom',
      {
        openCustomDocument: (uri) => ({ uri, dispose() {} }),
        resolveCustomEditor: (doc, panel) => {
          const file = doc.uri.fsPath;
          bomPanels.get(file)?.panel.dispose();
          bomPanels.set(file, new BomPanel(context, file, panel));
        },
      },
      { webviewOptions: { retainContextWhenHidden: true } },
    ),
    // Open With… on a schematic: looked at here, beside its board.
    vscode.window.registerCustomEditorProvider(
      'pcbcraft.schematic',
      {
        openCustomDocument: (uri) => ({ uri, dispose() {} }),
        resolveCustomEditor: (doc, panel) => {
          const file = doc.uri.fsPath;
          schPanels.get(file)?.panel.dispose();
          try {
            schPanels.set(file, new SchematicPanel(context, file, panel));
          } catch (e) {
            tell(e);
          }
        },
      },
      { webviewOptions: { retainContextWhenHidden: true } },
    ),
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
            tell(e);
          }
        },
      },
      { webviewOptions: { retainContextWhenHidden: true } },
    ),
  );
}

/// PCBCraft's skills for Claude (~/.claude/skills): offered once, kept up to date after. A skill
/// of the same name that is not PCBCraft's is left as it is.
async function skills(context, asked) {
  const src = [path.join(context.extensionPath, 'media', 'skills'), path.join(context.extensionPath, '..', 'skill')].find((d) => fs.existsSync(d));
  if (!src) return asked && vscode.window.showErrorMessage('PCBCraft: no skills packed with the extension.');
  const version = context.extension.packageJSON.version;
  const home = path.join(os.homedir(), '.claude', 'skills');
  const mark = '.pcbcraft-skill';
  const names = fs.readdirSync(src).filter((n) => fs.existsSync(path.join(src, n, 'SKILL.md')));
  const state = (n) => {
    const d = path.join(home, n);
    if (!fs.existsSync(d)) return 'missing';
    if (!fs.existsSync(path.join(d, mark))) return 'theirs';
    return fs.readFileSync(path.join(d, mark), 'utf8').trim() === version ? 'current' : 'old';
  };
  const old = names.filter((n) => state(n) === 'old');
  const missing = names.filter((n) => state(n) === 'missing');
  let take = old;
  // Each skill is offered once: a skill new in this version is offered even when the others were.
  const offered = context.globalState.get('skillsOfferedNames') || [];
  const fresh = missing.filter((n) => !offered.includes(n));
  if (missing.length && (asked || fresh.length)) {
    await context.globalState.update('skillsOfferedNames', [...new Set(offered.concat(missing))]);
    const go = asked ? 'Install' : await vscode.window.showInformationMessage(`PCBCraft: let Claude use PCBCraft's skills (${missing.join(', ')}): placing, routing, setting a board up, net classes, parts' 3D models, test jigs, boxes and printing them, reporting faults? They go to ~/.claude/skills.`, 'Install', 'Not now');
    if (go === 'Install') take = take.concat(missing);
  }
  for (const n of take) {
    const d = path.join(home, n);
    fs.rmSync(d, { recursive: true, force: true });
    fs.cpSync(path.join(src, n), d, { recursive: true });
    fs.writeFileSync(path.join(d, mark), `${version}\n`);
  }
  if (take.length) log().appendLine(`skills ${take.join(', ')} ${version} → ${home}`);
  if (asked) {
    const theirs = names.filter((n) => state(n) === 'theirs');
    vscode.window.showInformationMessage(`PCBCraft: skills ${names.filter((n) => state(n) === 'current').join(', ') || 'none'} in ~/.claude/skills${theirs.length ? `; ${theirs.join(', ')} left as they are (not PCBCraft's)` : ''}. A new Claude session sees them.`);
  }
}

function deactivate() {
  panels.forEach((p) => p.dispose());
  schPanels.forEach((p) => p.dispose());
  bomPanels.forEach((p) => p.dispose());
}

/// Board and schematic of the same project: in the same folder.
function sameProject(a, b) {
  return path.dirname(a) === path.dirname(b);
}

/// A pick in one tab shown in the others of its project: parts by reference, nets by name and a pin.
function probe(from, m) {
  for (const p of [...panels.values(), ...schPanels.values()]) if (p !== from && sameProject(p.root || p.file, from.root || from.file)) p.emit('probe', m);
}

/// The schematic of a board (or a schematic file), beside it.
async function openSchematic(context, file) {
  if (!file) file = [...panels.values()].find((p) => p.panel.active)?.file || [...panels.keys()][0] || vscode.window.activeTextEditor?.document.uri.fsPath;
  let sch = file?.endsWith('.kicad_sch') ? file : null;
  if (!sch && file) {
    const twin = file.replace(/\.kicad_pcb$/, '.kicad_sch');
    if (fs.existsSync(twin)) sch = twin;
    else {
      const pro = fs.readdirSync(path.dirname(file)).find((f) => f.endsWith('.kicad_pro'));
      const top = pro && path.join(path.dirname(file), pro.replace(/\.kicad_pro$/, '.kicad_sch'));
      if (top && fs.existsSync(top)) sch = top;
    }
  }
  if (!sch) {
    const found = await vscode.workspace.findFiles('**/*.kicad_sch', '**/{node_modules,.git,backups}/**', 200);
    const pick = await vscode.window.showQuickPick(found.map((u) => ({ label: path.basename(u.fsPath), description: vscode.workspace.asRelativePath(u), u })), { placeHolder: 'Which schematic?' });
    if (!pick) return;
    sch = pick.u.fsPath;
  }
  const had = [...schPanels.values()].find((p) => p.file === sch || (p.root && sameProject(p.root, sch)));
  if (had) return had.panel.reveal(vscode.ViewColumn.Beside, true);
  try {
    schPanels.set(sch, new SchematicPanel(context, sch));
  } catch (e) {
    tell(e);
  }
}

/// The board of a schematic, beside it.
async function openBoardOf(context, sch) {
  const dir = path.dirname(sch);
  const stem = path.join(dir, path.basename(sch, '.kicad_sch') + '.kicad_pcb');
  const any = fs.readdirSync(dir).filter((f) => f.endsWith('.kicad_pcb'));
  const board = fs.existsSync(stem) ? stem : any.length ? path.join(dir, any[0]) : null;
  if (!board) return vscode.window.showInformationMessage('PCBCraft: no board beside this schematic yet. `pcbcraft new` makes one from it.');
  const had = panels.get(board);
  if (had) return had.panel.reveal(vscode.ViewColumn.Beside, true);
  await open(context, vscode.Uri.file(board));
}

/// The pcbcraft program is not on this machine.
class Missing extends Error {}

/// The pcbcraft program: as set, or found where it is usually installed. Where there is none it is
/// offered from the releases, unless `quiet`.
function program(quiet) {
  const set = vscode.workspace.getConfiguration('pcbcraft').get('path');
  if (set) return set;
  const name = process.platform === 'win32' ? 'pcbcraft.exe' : 'pcbcraft';
  const dirs = (process.env.PATH || '').split(path.delimiter).concat([path.join(os.homedir(), '.local', 'bin'), path.join(os.homedir(), '.cargo', 'bin'), install.home()]);
  for (const d of dirs) {
    const p = path.join(d, name);
    if (d && fs.existsSync(p)) return p;
  }
  if (!quiet && ours) fetchProgram(ours, false, 'the pcbcraft program, which does the work behind the tabs, was not found on this machine.');
  throw new Missing('pcbcraft was not found: install it (PCBCraft: Install or update the pcbcraft program) or set pcbcraft.path');
}

/// What went wrong, said once: that the program is missing is said by the offer to fetch it.
function tell(e) {
  if (!(e instanceof Missing)) vscode.window.showErrorMessage(String(e.message || e));
}

/// At the start: the program looked for, put where the terminals find it, and compared with the
/// engine this extension's page was made beside.
async function startup(context) {
  let exe;
  try {
    exe = program(true);
  } catch (e) {
    return fetchProgram(context, false, 'the pcbcraft program, which does the work behind the tabs, was not found on this machine.');
  }
  onPath(context, exe);
  // A program the person set themselves is theirs to keep up.
  if (vscode.workspace.getConfiguration('pcbcraft').get('path')) return;
  const made = path.join(context.extensionPath, 'media', 'needs');
  if (!fs.existsSync(made)) return;
  const needs = fs.readFileSync(made, 'utf8').trim();
  const have = await install.version(exe);
  const pair = `${have}<${needs}`;
  // Asked once for each pair of versions: "Not now" is an answer.
  if (!install.older(have, needs) || context.globalState.get('updateOffered') === pair) return;
  await context.globalState.update('updateOffered', pair);
  // Only the program this extension's own folder holds is replaced; one found elsewhere (a build
  // of the person's own, a package) is theirs, and a newer one put beside it would not be the one found.
  if (path.dirname(exe) !== install.home()) return vscode.window.showWarningMessage(`PCBCraft: ${exe} is pcbcraft ${have}, older than the ${needs} this extension was made with. Some of the tabs may not work until it is updated.`);
  await fetchProgram(context, false, `pcbcraft ${have} on this machine is older than the ${needs} this extension was made with.`);
}

/// The folder of the program on the PATH of VS Code's terminals, where an AI and the person run
/// it, when it is not there already (~/.local/bin is not, on a Mac as it comes).
function onPath(context, exe) {
  const dir = path.dirname(exe);
  const env = context.environmentVariableCollection;
  if ((process.env.PATH || '').split(path.delimiter).includes(dir)) return env.delete('PATH');
  env.description = 'pcbcraft, where the PCBCraft extension found it';
  env.append('PATH', path.delimiter + dir);
}

let fetching = null;
// When the person last said no to the offer: it is not made again on its own for a while.
let declined = 0;
/// The program fetched from the project's releases into its usual folder: asked first (`why` says
/// what for), or at once when the person asked for it themselves. One question at a time, and
/// after a no not again for five minutes: every tab and check that needs the program comes here.
function fetchProgram(context, asked, why) {
  if (!asked && Date.now() - declined < 300000) return Promise.resolve();
  fetching ||= (async () => {
    const where = install.home();
    const shown = where.startsWith(os.homedir()) && process.platform !== 'win32' ? `~${where.slice(os.homedir().length)}` : where;
    if (!install.asset()) {
      const how = await vscode.window.showErrorMessage(`PCBCraft: there is no ready-made pcbcraft for ${process.platform} ${process.arch}. It builds from the source with Rust alone.`, 'How to build it');
      if (how) vscode.env.openExternal(vscode.Uri.parse('https://github.com/hardcraft-ai/pcbcraft#with-claude-code'));
      return;
    }
    const go = asked ? 'Install' : await vscode.window.showInformationMessage(`PCBCraft: ${why} Fetch the latest release from github.com/hardcraft-ai/pcbcraft into ${shown}?`, 'Install', 'Set the path', 'Not now');
    if (go === 'Set the path') return vscode.commands.executeCommand('workbench.action.openSettings', 'pcbcraft.path');
    if (go !== 'Install') {
      declined = Date.now();
      return;
    }
    try {
      const exe = await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: 'PCBCraft: fetching the pcbcraft program' }, () => install.install({ dir: where }));
      const v = await install.version(exe);
      onPath(context, exe);
      log().appendLine(`pcbcraft ${v} → ${exe}`);
      vscode.window.showInformationMessage(`PCBCraft: pcbcraft ${v} is in ${shown}. Tabs opened from now on use it; a new terminal finds it too.`);
    } catch (e) {
      const page = await vscode.window.showErrorMessage(`PCBCraft: the program was not fetched: ${e.message || e}`, 'Open the releases');
      if (page) vscode.env.openExternal(vscode.Uri.parse('https://github.com/hardcraft-ai/pcbcraft/releases/latest'));
    }
  })().finally(() => {
    fetching = null;
  });
  return fetching;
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
    tell(e);
  }
}

/// Place the parts of the board in the tab on the GPU: the tab's page drives it (WebGPU), shows
/// the candidates while they move and writes the best into the board file, kept as a restore point.
async function gpuPlace(uri) {
  const file = uri?.fsPath || [...panels.values()].find((p) => p.panel.active)?.file || [...panels.keys()][0];
  const p = file && panels.get(file);
  if (!p) return vscode.window.showInformationMessage('PCBCraft: open the board first (PCBCraft: Open the board).');
  p.panel.reveal();
  p.panel.webview.postMessage({ type: 'gplace', note: 'placed on the GPU' });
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
    this.context = context;
    this.faults = [];
    this.memory = context.workspaceState;
    const dir = page(context);
    const options = { enableScripts: true, retainContextWhenHidden: true, localResourceRoots: [vscode.Uri.file(dir), vscode.Uri.file(context.extensionPath)] };
    this.overlay = vscode.Uri.file(path.join(context.extensionPath, 'overlay.js'));
    this.panel = panel || vscode.window.createWebviewPanel('pcbcraft', `PCBCraft · ${path.basename(file, '.kicad_pcb')}`, vscode.ViewColumn.Beside, options);
    this.panel.webview.options = options;
    this.panel.webview.html = this.html(dir);
    this.serve();
    this.panel.webview.onDidReceiveMessage((m) => this.receive(m));
    this.panel.onDidDispose(() => this.dispose());
    this.watch();
    this.watchAI().catch((e) => log().appendLine(`watch: ${e}`));
    this.watchNotes();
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
    else if (m.type === 'gplace') window.pcbcraft?.gpuPlace({ save: true, note: m.note || '' });
  });
  window.__TAURI__ = {
    core: { invoke: (cmd, args) => new Promise((resolve, reject) => { const id = next++; waiting.set(id, { resolve, reject }); host.postMessage({ type: 'call', id, cmd, args }); }) },
    event: { listen: async (ev, fn) => { (handlers[ev] ||= []).push(fn); return () => {}; } },
    dialog: { open: async () => { host.postMessage({ type: 'call', id: 0, cmd: 'pick' }); return null; } },
  };
  // For the tab's own scripts (overlay.js): the page's events, and the extension.
  window.__pcbcraftHost = { on: (ev, fn) => (handlers[ev] ||= []).push(fn), post: (m) => host.postMessage(m) };
  // Show Claude: what the person sees and has picked, into the chat beside.
  window.addEventListener('DOMContentLoaded', () => {
    const bar = document.querySelector('.bar');
    if (!bar) return;
    const seg = document.createElement('div');
    seg.className = 'seg';
    seg.innerHTML = '<button id="t_claude" title="The view as you see it, the parts you picked and the net, into the chat with Claude">Show Claude</button>';
    bar.appendChild(seg);
    // The board on paper at its true size, and the project in KiCad.
    const more = document.createElement('div');
    more.className = 'seg';
    more.innerHTML = '<button id="t_sch" title="The schematic beside, linked: what you click there is shown here, and the other way">Schematic</button><button id="t_proof" title="The board at its true size on paper, as a PDF opened to be printed: print at 100 %, the ruler on each page tells">Proof on paper</button><button id="t_kicad" title="The project in KiCad, its schematic and board a click away">KiCad</button>';
    bar.appendChild(more);
    more.querySelector('#t_sch').addEventListener('click', () => host.postMessage({ type: 'schematic' }));
    more.querySelector('#t_proof').addEventListener('click', () => host.postMessage({ type: 'proof' }));
    more.querySelector('#t_kicad').addEventListener('click', () => host.postMessage({ type: 'kicad' }));
    seg.firstChild.addEventListener('click', () => {
      const P = window.pcbcraft;
      const b = P?.board();
      if (!b) return;
      const v = P.view;
      const parts = [...v.selection].map((i) => b.parts[i]).filter(Boolean).map((p) => ({ ref: p.ref, value: p.value, footprint: p.footprint, x: p.x, y: p.y, rot: p.rot, locked: p.locked, back: !!p.back }));
      const net = v.net ? b.nets[v.net.net] ?? String(v.net.net) : null;
      const flat = document.querySelector('[data-mode="flat"]')?.classList.contains('on');
      host.postMessage({ type: 'show', parts, net, view: flat ? '2D' : document.querySelector('[data-mode].on')?.textContent || '3D', png: flat ? P.flat.snapshot() : v.snapshot() });
    });
  });
})();
</script>`;
    // Here the board alone, without the app's side panels: the bigger work is asked of the AI, the
    // history is git's.
    const tab = '<style>aside.left,aside.right{display:none!important}body{grid-template-columns:1fr!important}</style>';
    const head = `${tab}<base href="${base}"><meta http-equiv="Content-Security-Policy" content="${csp}">${shim}`;
    const overlay = `<script src="${w.asWebviewUri(this.overlay)}"></script>`;
    return fs.readFileSync(path.join(dir, 'index.html'), 'utf8').replace('<head>', `<head>${head}${overlay}`);
  }

  async receive(m) {
    if (m.type === 'view_ask') return this.emit('view_state', this.memory.get('view:' + this.file) || {});
    if (m.type === 'view_state') return this.memory.update('view:' + this.file, m.state);
    if (m.type === 'proof') return this.proof().catch((e) => vscode.window.showErrorMessage(`PCBCraft: ${e.message || e}`));
    if (m.type === 'kicad') return this.kicad().catch((e) => vscode.window.showErrorMessage(`PCBCraft: ${e.message || e}`));
    if (m.type === 'show') return this.showClaude(m).catch((e) => vscode.window.showErrorMessage(`PCBCraft: ${e.message || e}`));
    if (m.type === 'probe') return probe(this, { refs: m.refs || [], nets: m.nets || [] });
    if (m.type === 'schematic') return openSchematic(this.context, this.file);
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

  /// The board as it stands in the tab, at its true size on paper: a PDF kept in the repository's
  /// git folder (nothing left in the person's work), opened in the system's viewer to be printed.
  async proof() {
    const gitdir = (await git(path.dirname(this.file), ['rev-parse', '--absolute-git-dir']).catch(() => '')).trim();
    const dir = gitdir ? path.join(gitdir, 'pcbcraft', 'proof') : path.join(os.tmpdir(), 'pcbcraft-proof');
    fs.mkdirSync(dir, { recursive: true });
    const paper = vscode.workspace.getConfiguration('pcbcraft').get('paper', 'a4');
    const r = JSON.parse(await this.ask('make_proof', { paper, dir }));
    vscode.window.showInformationMessage(`PCBCraft: ${r.pages} page(s) of ${r.paper} opened to be printed. Print at 100 %, not fitted to the page, and measure the ruler at the top.`);
  }

  /// The project in KiCad's own window, schematic and board a click away: the .kicad_pro beside
  /// the board, or the board itself where there is none.
  async kicad() {
    const pro = this.file.replace(/\.kicad_pcb$/, '.kicad_pro');
    const target = fs.existsSync(pro) ? pro : this.file;
    if (process.platform === 'darwin') {
      await new Promise((resolve, reject) => cp.execFile('open', ['-a', 'KiCad', target], (e) => (e ? cp.execFile('open', [target], (e2) => (e2 ? reject(e2) : resolve())) : resolve())));
    } else {
      await vscode.env.openExternal(vscode.Uri.file(target));
    }
  }

  /// What the person points at, as a note and a picture beside the board's repository (in its
  /// git folder, so that nothing is left in their work), mentioned in Claude's chat.
  async showClaude(m) {
    const dir0 = path.dirname(this.file);
    const gitdir = (await git(dir0, ['rev-parse', '--absolute-git-dir']).catch(() => '')).trim();
    const dir = gitdir ? path.join(gitdir, 'pcbcraft', 'look') : path.join(os.tmpdir(), 'pcbcraft-look');
    fs.mkdirSync(dir, { recursive: true });
    // The last twenty are kept.
    const old = fs.readdirSync(dir).filter((f) => f.startsWith('look-')).sort();
    for (const f of old.slice(0, Math.max(0, old.length - 38))) fs.rmSync(path.join(dir, f), { force: true });
    const stamp = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
    const png = path.join(dir, `look-${stamp}.png`);
    const note = path.join(dir, `look-${stamp}.md`);
    fs.writeFileSync(png, Buffer.from(String(m.png).split(',').pop(), 'base64'));
    const f2 = (v) => Number(v).toFixed(2);
    const lines = [
      `# Pointed at on the board`,
      '',
      `Board: ${this.file}`,
      `Picture: ${png} (the ${m.view} view of PCBCraft's tab as the person sees it now)`,
      m.parts.length ? `Parts picked (${m.parts.length}):` : 'No part picked.',
      ...m.parts.slice(0, 40).map((p) => `- ${p.ref} ${p.value || ''} (${p.footprint || '?'}) at ${f2(p.x)}, ${f2(p.y)} mm, ${f2(p.rot)}°${p.back ? ', back' : ''}${p.locked ? ', locked' : ''}`),
      m.net ? `Net picked: ${m.net}` : 'No net picked.',
      '',
      'Coordinates are KiCad\'s, in mm. Work on the board with the pcbcraft command (skill pcbcraft); the tab draws the file again when it is written.',
    ];
    fs.writeFileSync(note, lines.join('\n') + '\n');
    const uris = [vscode.Uri.file(note), vscode.Uri.file(png)];
    try {
      await vscode.commands.executeCommand('claude-vscode.addToChat', uris[0], uris);
    } catch {
      await vscode.env.clipboard.writeText(`@${note} @${png}`);
      vscode.window.showInformationMessage('PCBCraft: Claude Code was not found; the note and picture are on the clipboard to paste into a chat.');
    }
  }

  look(x, y) {
    this.panel.reveal(undefined, true);
    this.emit('look', { x, y });
  }

  /// Where the AI works on the board, as its pcbcraft commands tell it (engine/src/watch.rs): an
  /// editor showing the board says so in the repository's git folder, and reads the trail.
  async watchAI() {
    const gitdir = (await git(path.dirname(this.file), ['rev-parse', '--absolute-git-dir']).catch(() => '')).trim();
    if (!gitdir) return;
    const dir = path.join(gitdir, 'pcbcraft');
    fs.mkdirSync(dir, { recursive: true });
    this.watchOn = path.join(dir, 'watch.on');
    fs.writeFileSync(this.watchOn, `${process.pid}\n`);
    // Marks set before the tab was opened: shown once the page has the board.
    const lit = path.join(dir, 'highlight.json');
    const real0 = fs.realpathSync(this.file);
    if (fs.existsSync(lit)) {
      try {
        const j = JSON.parse(fs.readFileSync(lit, 'utf8'));
        if (j.board === real0) for (const ms of [2500, 6000]) setTimeout(() => this.emit('ai', j), ms);
      } catch {}
    }
    const trail = path.join(dir, 'watch.jsonl');
    let at = fs.existsSync(trail) ? fs.statSync(trail).size : 0;
    const real = fs.realpathSync(this.file);
    this.aiTimer = setInterval(() => {
      let size;
      try {
        size = fs.statSync(trail).size;
      } catch {
        return;
      }
      if (size < at) at = 0;
      if (size === at) return;
      const buf = Buffer.alloc(size - at);
      const fd = fs.openSync(trail, 'r');
      fs.readSync(fd, buf, 0, buf.length, at);
      fs.closeSync(fd);
      at = size;
      for (const l of buf.toString('utf8').split('\n')) {
        let j;
        try {
          j = JSON.parse(l);
        } catch {
          continue;
        }
        // Another board of the same repository: not this tab's.
        if (j.board && j.board !== real) continue;
        this.emit('ai', j);
      }
    }, 250);
  }

  /// The project's notes beside the board (pcbcraft notes): read again whenever the file changes,
  /// by a command or by hand, and shown on the board.
  watchNotes() {
    const file = path.join(path.dirname(this.file), 'pcbcraft-notes.md');
    let seen = -1;
    const look = (again) => {
      let t = 0;
      try {
        t = fs.statSync(file).mtimeMs;
      } catch {}
      if (t === seen && !again) return;
      seen = t;
      if (!t) return this.emit('notes', []);
      run(['notes', this.file, '--json'])
        .then((out) => this.emit('notes', JSON.parse(out)))
        .catch((e) => log().appendLine(`notes: ${e}`));
    };
    // The page takes a moment to have the board: told again once it has.
    for (const ms of [0, 2500, 6000]) setTimeout(() => look(true), ms);
    this.notesTimer = setInterval(() => look(false), 1000);
  }

  dispose() {
    clearInterval(this.notesTimer);
    clearInterval(this.aiTimer);
    if (this.watchOn) fs.rmSync(this.watchOn, { force: true });
    clearInterval(this.timer);
    this.proc?.kill();
    diagnostics.delete(vscode.Uri.file(this.file));
    panels.delete(this.file);
  }
}

/// A schematic in a tab: KiCad's drawing of each sheet with what is under the pointer, picked and
/// lit over it (app/dist/sch.html), linked to the board's tab. Drawn again when a sheet's file
/// changes, by KiCad, the AI or a hand.
class SchematicPanel {
  constructor(context, file, panel) {
    this.context = context;
    this.file = file;
    const dir = page(context);
    const key = require('crypto').createHash('sha1').update(file).digest('hex').slice(0, 12);
    this.cache = path.join(os.tmpdir(), 'pcbcraft-sch', key);
    fs.mkdirSync(this.cache, { recursive: true });
    const options = { enableScripts: true, retainContextWhenHidden: true, localResourceRoots: [vscode.Uri.file(dir), vscode.Uri.file(this.cache)] };
    this.panel = panel || vscode.window.createWebviewPanel('pcbcraft.sch', `Schematic · ${path.basename(file, '.kicad_sch')}`, vscode.ViewColumn.Beside, options);
    this.panel.webview.options = options;
    this.panel.webview.html = this.html(dir);
    this.panel.webview.onDidReceiveMessage((m) => this.receive(m));
    this.panel.onDidDispose(() => this.dispose());
    this.files = [file];
    this.watch();
    this.watchAI().catch((e) => log().appendLine(`watch: ${e}`));
  }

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
    ].join('; ');
    const shim = `<script>
(() => {
  const host = acquireVsCodeApi();
  const handlers = {};
  window.addEventListener('message', (e) => {
    const m = e.data;
    if (m.type === 'event') (handlers[m.event] || []).forEach((f) => f({ payload: m.payload }));
  });
  window.__pcbcraftHost = { on: (ev, fn) => (handlers[ev] ||= []).push(fn), post: (m) => host.postMessage(m) };
  window.__pcbcraftFocus = ${JSON.stringify(path.basename(this.file))};
  window.__pcbcraftCamera = ${JSON.stringify(this.context.workspaceState.get(`sch.camera:${this.file}`) || null).replace(/</g, '\\u003c')};
})();
</script>`;
    const head = `<base href="${base}"><meta http-equiv="Content-Security-Policy" content="${csp}">${shim}`;
    return fs.readFileSync(path.join(dir, 'sch.html'), 'utf8').replace('<head>', `<head>${head}`);
  }

  emit(event, payload) {
    this.panel.webview.postMessage({ type: 'event', event, payload });
  }

  async receive(m) {
    const fail = (e) => vscode.window.showErrorMessage(`PCBCraft: ${e.message || e}`);
    if (m.type === 'ready') return this.refresh(false);
    // Where one is looking, for the tab opened again after a reload.
    if (m.type === 'camera') return this.context.workspaceState.update(`sch.camera:${this.file}`, m.camera);
    if (m.type === 'probe') return probe(this, { refs: m.refs || [], nets: m.nets || [] });
    if (m.type === 'board') return openBoardOf(this.context, this.root || this.file).catch(fail);
    if (m.type === 'style') {
      // The project's style: kept beside its schematic, for the AI's changes as for the drawing.
      return run(['schematic', 'style', this.root || this.file, String(m.name)])
        .then(() => this.refresh(true))
        .catch(fail);
    }
    if (m.type === 'kicad') return this.kicad().catch(fail);
    if (m.type === 'show') return this.showClaude(m).catch(fail);
    if (m.type === 'group' || m.type === 'edge') return this.placement(m).catch(fail);
  }

  /// The picked parts into a placement group, out of one or kept out, or one part bound to an edge:
  /// the fields PCBCraft Group and PCBCraft Edge, written by `pcbcraft schematic group / edge`. The
  /// page is told what came of it and drawn again.
  async placement(m) {
    const word = (w) => typeof w === 'string' && /^[A-Za-z0-9_#+.][A-Za-z0-9_#+.\-]*$/.test(w);
    const refs = (m.type === 'edge' ? [m.ref] : m.refs || []).filter(word);
    if (!refs.length) return;
    const file = this.root || this.file;
    let args;
    if (m.type === 'edge') {
      if (!['top', 'bottom', 'left', 'right', 'none'].includes(m.edge)) return;
      args = ['schematic', 'edge', file, refs[0], m.edge];
    } else if (m.how === 'remove') args = ['schematic', 'group', file, '--remove', ...refs];
    else {
      const name = m.how === 'none' ? 'none' : m.name;
      if (!word(name)) return this.emit('said', `A group's name is one word of letters, digits and - (not "${name}").`);
      args = ['schematic', 'group', file, name, ...refs];
    }
    try {
      const out = await run(args);
      const said = out.split('\n').filter((l) => /^(group|edge) /.test(l)).map((l) => l.replace(/\s+/g, ' ').trim());
      this.emit('said', `${said.join(' · ') || 'Written.'} — pcbcraft fields carries it onto the board.`);
      this.refresh(true);
    } catch (e) {
      this.emit('said', `Not written: ${e.message || e}`);
      throw e;
    }
  }

  /// Read the schematic and have KiCad draw its sheets; the page gets both.
  async refresh(keep) {
    if (this.busy) return void (this.again = true);
    this.busy = true;
    try {
      const data = JSON.parse(await run(['schematic', this.file, '--json', '--svg', this.cache]));
      this.root = data.root;
      const dir = path.dirname(data.root);
      // Its sheets, and its style: a change to either draws it again.
      this.files = [...new Set(data.sheets.map((s) => path.join(dir, s.file))), path.join(dir, 'schematic-style.json')];
      const v = Date.now();
      const svgs = Object.fromEntries(data.sheets.filter((s) => s.svg).map((s) => [s.svg, `${this.panel.webview.asWebviewUri(vscode.Uri.file(path.join(this.cache, s.svg)))}?v=${v}`]));
      this.emit('schematic', { data, svgs, keep });
    } catch (e) {
      this.emit('error', `The schematic could not be read: ${e.message || e}`);
    } finally {
      this.busy = false;
      if (this.again) {
        this.again = false;
        this.refresh(true);
      }
    }
  }

  /// Drawn again when any of its sheets' files is written: their times asked every second.
  watch() {
    const times = () => this.files.map(mtime).join(',');
    let last = times();
    let timer = null;
    this.timer = setInterval(() => {
      const now = times();
      if (now === last) return;
      clearTimeout(timer);
      timer = setTimeout(() => {
        if (times() !== now) return;
        last = now;
        this.refresh(true);
      }, 400);
    }, 1000);
  }

  /// The AI's marks (pcbcraft highlight) on the boards of this folder are shown here too.
  async watchAI() {
    const gitdir = (await git(path.dirname(this.file), ['rev-parse', '--absolute-git-dir']).catch(() => '')).trim();
    if (!gitdir) return;
    const trail = path.join(gitdir, 'pcbcraft', 'watch.jsonl');
    let at = fs.existsSync(trail) ? fs.statSync(trail).size : 0;
    const dir = fs.realpathSync(path.dirname(this.file));
    this.aiTimer = setInterval(() => {
      let size;
      try {
        size = fs.statSync(trail).size;
      } catch {
        return;
      }
      if (size < at) at = 0;
      if (size === at) return;
      const buf = Buffer.alloc(size - at);
      const fd = fs.openSync(trail, 'r');
      fs.readSync(fd, buf, 0, buf.length, at);
      fs.closeSync(fd);
      at = size;
      for (const l of buf.toString('utf8').split('\n')) {
        let j;
        try {
          j = JSON.parse(l);
        } catch {
          continue;
        }
        if (j.highlight && (!j.board || path.dirname(j.board) === dir)) this.emit('ai', j);
      }
    }, 300);
  }

  async kicad() {
    const pro = (this.root || this.file).replace(/\.kicad_sch$/, '.kicad_pro');
    const target = fs.existsSync(pro) ? pro : this.root || this.file;
    if (process.platform === 'darwin') {
      await new Promise((resolve, reject) => cp.execFile('open', ['-a', 'KiCad', target], (e) => (e ? cp.execFile('open', [target], (e2) => (e2 ? reject(e2) : resolve())) : resolve())));
    } else {
      await vscode.env.openExternal(vscode.Uri.file(target));
    }
  }

  /// What the person looks at on the schematic, as a note and a picture, into Claude's chat.
  async showClaude(m) {
    const gitdir = (await git(path.dirname(this.file), ['rev-parse', '--absolute-git-dir']).catch(() => '')).trim();
    const dir = gitdir ? path.join(gitdir, 'pcbcraft', 'look') : path.join(os.tmpdir(), 'pcbcraft-look');
    fs.mkdirSync(dir, { recursive: true });
    const stamp = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
    const png = path.join(dir, `look-${stamp}.png`);
    const note = path.join(dir, `look-${stamp}.md`);
    fs.writeFileSync(png, Buffer.from(String(m.png).split(',').pop(), 'base64'));
    const lines = [
      '# Pointed at on the schematic',
      '',
      `Schematic: ${this.root || this.file}`,
      `Sheet: ${m.sheet}`,
      `Picture: ${png} (the sheet as the person sees it in PCBCraft's schematic tab)`,
      m.parts.length ? `Parts picked (${m.parts.length}):` : 'No part picked.',
      ...m.parts.slice(0, 40).map((p) => `- ${p.ref} ${p.value || ''} (${p.footprint || 'no footprint'})`),
      m.nets.length ? `Nets picked: ${m.nets.join(', ')}` : 'No net picked.',
      '',
      '`pcbcraft schematic FILE --json` gives every sheet with its symbols, pins and nets; the board beside has the same parts and nets.',
    ];
    fs.writeFileSync(note, lines.join('\n') + '\n');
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
    clearInterval(this.aiTimer);
    for (const [k, v] of schPanels) if (v === this) schPanels.delete(k);
  }
}

/// SourceCraft, when installed: the organisation's parts catalogue the bill of materials is seen through.
function sourcecraft() {
  const set = vscode.workspace.getConfiguration('pcbcraft').get('sourcecraft');
  if (set) return set;
  const name = process.platform === 'win32' ? 'sourcecraft.exe' : 'sourcecraft';
  const dirs = (process.env.PATH || '').split(path.delimiter).concat([path.join(os.homedir(), '.local', 'bin'), path.join(os.homedir(), '.cargo', 'bin')]);
  return dirs.map((d) => d && path.join(d, name)).find((p) => p && fs.existsSync(p)) || null;
}

/// The bill of materials of a board in a tab: `pcbcraft bom --json --catalogue` (through
/// `sourcecraft bom` for an older pcbcraft), read again whenever the board is written. Files go out through a save dialog.
class BomPanel {
  constructor(context, file, panel) {
    this.file = file;
    this.boards = context.workspaceState.get(`bom.boards:${file}`) || 10;
    this.context = context;
    this.panel = panel;
    const media = vscode.Uri.file(context.extensionPath);
    panel.webview.options = { enableScripts: true, localResourceRoots: [media] };
    panel.title = `BOM · ${path.basename(file, '.kicad_pcb')}`;
    const nonce = Math.random().toString(36).slice(2);
    const src = (f) => panel.webview.asWebviewUri(vscode.Uri.file(path.join(context.extensionPath, f)));
    panel.webview.html = `<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src ${panel.webview.cspSource}; script-src 'nonce-${nonce}'">
<link rel="stylesheet" href="${src('bom.css')}"></head><body>
<div class="bar">
  <b>${path.basename(file)}</b>
  <label>for <input id="boards" type="number" min="1" value="${this.boards}"> boards</label>
  <input id="q" type="search" placeholder="Filter">
  <span id="busy" class="muted"></span>
  <span class="grow"></span>
  <button id="prices" title="Ask JLCPCB for price and stock of each number (slowly, kept on disk)">Ask prices</button>
  <button id="csv">CSV</button><button id="jlc" title="JLCPCB's assembly BOM">JLCPCB BOM</button><button id="json">JSON</button>
</div>
<div id="summary"></div><div id="extra"></div><div id="table"></div>
<script nonce="${nonce}" src="${src('bom.js')}"></script></body></html>`;
    panel.webview.onDidReceiveMessage((m) => this.message(m));
    panel.onDidDispose(() => this.dispose());
    let last = mtime(file);
    this.timer = setInterval(() => {
      const now = mtime(file);
      if (now && now !== last) {
        last = now;
        clearTimeout(this.later);
        this.later = setTimeout(() => this.load(false), 800);
      }
    }, 1500);
  }

  async message(m) {
    if (m.ready) return this.load(false);
    if (m.boards) {
      this.boards = m.boards;
      this.context.workspaceState.update(`bom.boards:${this.file}`, m.boards);
      return this.load(!!m.prices);
    }
    if (m.save) {
      const to = await vscode.window.showSaveDialog({ defaultUri: vscode.Uri.file(path.join(path.dirname(this.file), m.save.name)) });
      if (!to) return;
      fs.writeFileSync(to.fsPath, m.save.text);
      vscode.window.showInformationMessage(`Written ${vscode.workspace.asRelativePath(to)}`);
    }
  }

  async load(prices) {
    const post = (x) => this.panel.webview.postMessage(x);
    post({ busy: prices ? 'asking JLCPCB, a few seconds a number…' : 'reading…' });
    let text;
    const args = ['bom', this.file, '--json', '--boards', String(this.boards), ...(prices ? ['--prices'] : [])];
    // pcbcraft 0.0.20 and later see the lines through the SourceCraft catalogue themselves; an older
    // one goes through the sourcecraft command when it is installed.
    let seen = true;
    try {
      text = await run([...args, '--catalogue']);
    } catch (e) {
      seen = false;
      try {
        text = await run(args);
      } catch (e2) {
        return post({ error: `pcbcraft bom: ${e2}` });
      }
    }
    const sc = seen ? null : sourcecraft();
    if (sc) {
      try {
        text = await new Promise((resolve, reject) => {
          const p = cp.execFile(sc, ['bom', '-'], { maxBuffer: 1 << 28 }, (err, out, errs) => (err ? reject((errs || err.message).trim()) : resolve(out)));
          p.stdin.end(text);
        });
      } catch (e) {
        log().appendLine(`sourcecraft bom: ${e}`);
      }
    }
    try {
      post({ data: JSON.parse(text), board: path.basename(this.file) });
    } catch (e) {
      post({ error: `the bill of materials could not be read: ${e.message}` });
    }
  }

  dispose() {
    clearInterval(this.timer);
    clearTimeout(this.later);
    for (const [k, v] of bomPanels) if (v === this) bomPanels.delete(k);
  }
}

/// The assembly variants of a board (KiCad 10's own, in the board and its schematic): a part a
/// row, a variant a column, ticked where it is fitted. Every change goes through `pcbcraft variant`,
/// which writes both files; the table is read again when the board is written by anyone.
class VariantPanel {
  constructor(context, file, panel) {
    this.file = file;
    this.panel = panel;
    const media = vscode.Uri.file(context.extensionPath);
    panel.webview.options = { enableScripts: true, localResourceRoots: [media] };
    panel.title = `Variants · ${path.basename(file, '.kicad_pcb')}`;
    const nonce = Math.random().toString(36).slice(2);
    const src = (f) => panel.webview.asWebviewUri(vscode.Uri.file(path.join(context.extensionPath, f)));
    panel.webview.html = `<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src ${panel.webview.cspSource}; script-src 'nonce-${nonce}'">
<link rel="stylesheet" href="${src('bom.css')}"><link rel="stylesheet" href="${src('variants.css')}"></head><body>
<div class="bar">
  <b>${path.basename(file)}</b>
  <input id="q" type="search" placeholder="Filter">
  <span id="busy" class="muted"></span>
  <span class="grow"></span>
  <button id="add" title="A new build of the same board, fitting what the default fits until you untick">Add variant</button>
</div>
<div id="summary"></div><div id="cuts"></div><div id="table"></div>
<script nonce="${nonce}" src="${src('variants.js')}"></script></body></html>`;
    panel.webview.onDidReceiveMessage((m) => this.message(m).catch((e) => this.fail(e)));
    panel.onDidDispose(() => this.dispose());
    this.last = mtime(file);
    this.timer = setInterval(() => {
      const now = mtime(file);
      if (now && now !== this.last) {
        this.last = now;
        clearTimeout(this.later);
        this.later = setTimeout(() => this.load(), 800);
      }
    }, 1500);
  }

  fail(e) {
    vscode.window.showErrorMessage(`pcbcraft variant: ${e}`);
    this.load();
  }

  async change(args) {
    const out = await run(['variant', this.file, ...args]);
    log().appendLine(out.trim());
    this.last = mtime(this.file);
    await this.load();
  }

  async name(prompt, value) {
    return vscode.window.showInputBox({
      prompt,
      value,
      placeHolder: 'Lite, Measure, Base…',
      validateInput: (s) => (/^[A-Za-z0-9][A-Za-z0-9_.-]*$/.test(s.trim()) ? null : 'A short name: letters, digits, - _ . (it goes into file names)'),
    });
  }

  async message(m) {
    if (m.ready) return this.load();
    if (m.set) return this.change([m.set.variant === '' ? 'default' : m.set.variant, '--set', m.set.ref, m.set.fit ? '--fit' : '--dnp']);
    if (m.add) {
      const n = await this.name('Name of the new variant');
      if (n) return this.change([n.trim(), '--add']);
    }
    if (m.rename) {
      const n = await this.name(`New name for ${m.rename}`, m.rename);
      if (n && n.trim() !== m.rename) return this.change([m.rename, '--rename', n.trim()]);
    }
    if (m.remove) {
      const yes = await vscode.window.showWarningMessage(`Take variant ${m.remove} away from the board and the schematic?`, { modal: true }, 'Take away');
      if (yes) return this.change([m.remove, '--remove']);
    }
    if (m.value) {
      const v = await vscode.window.showInputBox({ prompt: `Value of ${m.value.ref} in ${m.value.variant}`, value: m.value.was });
      if (v !== undefined && v.trim()) return this.change([m.value.variant, '--set', m.value.ref, '--value', v.trim()]);
    }
  }

  async load() {
    const post = (x) => this.panel.webview.postMessage(x);
    post({ busy: 'reading…' });
    let text;
    try {
      text = await run(['variant', this.file, '--json']);
    } catch (e) {
      return post({ error: `pcbcraft variant: ${e}` });
    }
    try {
      post({ data: JSON.parse(text) });
    } catch (e) {
      post({ error: `the variants could not be read (a newer pcbcraft is needed: PCBCraft: Install or update the pcbcraft program): ${e.message}` });
    }
  }

  dispose() {
    clearInterval(this.timer);
    clearTimeout(this.later);
    for (const [k, v] of variantPanels) if (v === this) variantPanels.delete(k);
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
