// SPDX-License-Identifier: Apache-2.0
// The pcbcraft program fetched from the project's releases, for the person who got the extension
// from a marketplace and has nothing else yet. It does what install.sh does for the command (the
// same files, the same folder), with Node alone, so that it works on Windows too. Nothing here
// knows of VS Code: `node install.js DIR` puts the latest release into DIR, which is how it is tried.

const cp = require('child_process');
const fs = require('fs');
const https = require('https');
const os = require('os');
const path = require('path');

const REPO = 'hardcraft-ai/pcbcraft';

/// The release file for a machine, or null where none is made.
function asset(platform = process.platform, arch = process.arch) {
  return (
    {
      'darwin-arm64': 'pcbcraft-macos-arm64.tar.gz',
      'darwin-x64': 'pcbcraft-macos-x86_64.tar.gz',
      'linux-x64': 'pcbcraft-linux-x86_64.tar.gz',
      'win32-x64': 'pcbcraft-windows-x86_64.zip',
    }[`${platform}-${arch}`] || null
  );
}

/// Where the program goes: ~/.local/bin as install.sh has it; on Windows a folder of its own.
function home(platform = process.platform) {
  if (platform !== 'win32') return path.join(os.homedir(), '.local', 'bin');
  return path.join(process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local'), 'Programs', 'pcbcraft');
}

/// A file over https, the redirects of a release download followed.
function fetch(url, to, hops = 5) {
  return new Promise((resolve, reject) => {
    if (!url.startsWith('https://')) return reject(new Error(`not fetched, not https: ${url}`));
    https
      .get(url, { headers: { 'User-Agent': 'pcbcraft-vscode' } }, (res) => {
        if ([301, 302, 303, 307, 308].includes(res.statusCode) && res.headers.location) {
          res.resume();
          if (!hops) return reject(new Error(`too many redirects: ${url}`));
          return fetch(new URL(res.headers.location, url).href, to, hops - 1).then(resolve, reject);
        }
        if (res.statusCode !== 200) {
          res.resume();
          return reject(new Error(`${url}: ${res.statusCode}`));
        }
        const out = fs.createWriteStream(to);
        res.pipe(out);
        out.on('finish', () => out.close(() => resolve(to)));
        out.on('error', reject);
      })
      .on('error', reject);
  });
}

/// The system's own tar: it reads the .tar.gz of macOS and Linux, and on Windows the .zip as well.
function unpack(file, dir) {
  return new Promise((resolve, reject) => {
    cp.execFile('tar', ['-xf', file, '-C', dir], (e, _out, err) => (e ? reject(new Error(`tar: ${(err || e.message).trim()}`)) : resolve()));
  });
}

/// The release (the latest, or `version` as vX.Y.Z) put into `dir`. Answers the program's path.
async function install({ version = 'latest', dir = home(), base } = {}) {
  const name = asset();
  if (!name) throw new Error(`no ready-made pcbcraft for ${process.platform} ${process.arch}: it is built from the source (README, 'From source')`);
  const from = base || (version === 'latest' ? `https://github.com/${REPO}/releases/latest/download` : `https://github.com/${REPO}/releases/download/${version}`);
  const exe = process.platform === 'win32' ? '.exe' : '';
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'pcbcraft-'));
  try {
    await fetch(`${from}/${name}`, path.join(tmp, name));
    await unpack(path.join(tmp, name), tmp);
    fs.mkdirSync(dir, { recursive: true });
    let put = 0;
    // pcbcraft-store (the database) is beside the command from 0.0.41 on, pcbcraft-gpu from 0.1.7.
    for (const n of ['pcbcraft', 'pcbcraft-store', 'pcbcraft-gpu']) {
      const src = path.join(tmp, n + exe);
      if (!fs.existsSync(src)) continue;
      const dst = path.join(dir, n + exe);
      // Written beside and renamed into place: a program that is running is never written into.
      // Windows does not let a running program be replaced, but lets it be renamed away.
      const fresh = `${dst}.new`;
      fs.copyFileSync(src, fresh);
      fs.chmodSync(fresh, 0o755);
      if (process.platform === 'win32' && fs.existsSync(dst)) {
        fs.rmSync(`${dst}.old`, { force: true });
        fs.renameSync(dst, `${dst}.old`);
      }
      fs.renameSync(fresh, dst);
      put += 1;
    }
    if (!put) throw new Error(`${name} has no pcbcraft in it`);
    return path.join(dir, `pcbcraft${exe}`);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

/// What a pcbcraft says it is: "pcbcraft 0.1.0 (…)" as 0.1.0.
function version(exe) {
  return new Promise((resolve, reject) => {
    cp.execFile(exe, ['version'], { timeout: 20000 }, (e, out) => {
      const m = /(\d+\.\d+\.\d+)/.exec(String(out));
      if (e || !m) reject(new Error(`${exe} version: ${e ? e.message : 'no version in its answer'}`));
      else resolve(m[1]);
    });
  });
}

/// Is version a older than b, number by number.
function older(a, b) {
  const [x, y] = [a, b].map((v) => v.split('.').map(Number));
  for (let i = 0; i < 3; i += 1) if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) < (y[i] || 0);
  return false;
}

module.exports = { asset, home, install, version, older };

if (require.main === module) {
  const dir = process.argv[2];
  if (!dir) {
    console.error('node install.js DIR [vX.Y.Z]: the pcbcraft program of a release into DIR');
    process.exit(2);
  }
  install({ dir, version: process.argv[3] || 'latest' })
    .then(async (exe) => console.log(`${exe}: pcbcraft ${await version(exe)}`))
    .catch((e) => {
      console.error(String(e.message || e));
      process.exit(1);
    });
}
