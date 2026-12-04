#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
// A pull request's boards, reviewed as its code is: for each KiCad board the request changes, a
// comment with every place that changed, before and after, the change picked out. Runs in GitHub
// Actions and in Forgejo Actions alike (ci/board-diff.yml).
//
// The pictures go on a branch of their own (pcbcraft-diffs, pr-N/<commit>/), where the comment
// links them; the comment is one, written over at each push to the request.
//
// Environment: what Actions gives (GITHUB_EVENT_PATH, GITHUB_REPOSITORY, GITHUB_SERVER_URL,
// GITHUB_API_URL, GITHUB_TOKEN), and
//   PCBCRAFT             the pcbcraft program, default pcbcraft on the PATH
//   PCBCRAFT_PUBLIC_URL  the server's address as people reach it, when the runner reaches it by
//                        another (a runner in the LAN), default GITHUB_SERVER_URL
//   PCBCRAFT_DRY         set: write the comment to stdout, push and post nothing

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';

const env = process.env;
const MARK = '<!-- pcbcraft-board-diff -->';
const BRANCH = 'pcbcraft-diffs';
const sh = (cmd, args, opts = {}) => execFileSync(cmd, args, { encoding: 'utf8', maxBuffer: 1 << 28, ...opts });
const git = (...args) => sh('git', args).trim();

const event = JSON.parse(fs.readFileSync(env.GITHUB_EVENT_PATH, 'utf8'));
const pr = event.pull_request || event.issue;
if (!pr) {
  console.log('board-diff: not a pull request, nothing to do');
  process.exit(0);
}
const number = pr.number;
const head = pr.head?.sha || git('rev-parse', 'HEAD');
// What the request changes: since where it left its base.
const base = git('merge-base', pr.base?.sha || 'origin/HEAD', head);
const boards = git('diff', '--name-only', '--diff-filter=AMR', base, head, '--', '*.kicad_pcb').split('\n').filter(Boolean);
if (!boards.length) {
  console.log('board-diff: no board changed');
  process.exit(0);
}

const repo = env.GITHUB_REPOSITORY;
const server = (env.PCBCRAFT_PUBLIC_URL || env.GITHUB_SERVER_URL || 'https://github.com').replace(/\/$/, '');
const api = (env.GITHUB_API_URL || 'https://api.github.com').replace(/\/$/, '');
const forgejo = /\/api\/v1$/.test(api);
const raw = forgejo ? `${server}/${repo}/raw/branch/${BRANCH}` : `${server}/${repo}/raw/${BRANCH}`;
const program = env.PCBCRAFT || 'pcbcraft';
const short = head.slice(0, 8);

const work = fs.mkdtempSync(path.join(os.tmpdir(), 'board-diff-'));
const parts = [];
for (const board of boards) {
  let isNew = false;
  try {
    sh('git', ['cat-file', '-e', `${base}:${board}`], { stdio: 'ignore' });
  } catch {
    isNew = true;
  }
  if (isNew) {
    parts.push(`### ${board}\n\nA new board.\n`);
    continue;
  }
  const slug = board.replace(/[^\w.-]+/g, '_');
  const rel = `pr-${number}/${short}/${slug}`;
  const dir = path.join(work, rel);
  const md = path.join(work, `${slug}.md`);
  try {
    sh(program, ['diff', board, base.slice(0, 12), head.slice(0, 12), '--pictures', dir, '--markdown', md, '--picture-url', `${raw}/${rel}/`, '--title', board]);
  } catch (e) {
    // diff says by its exit code whether the boards differ: what it wrote counts all the same.
    if (!fs.existsSync(md)) {
      parts.push(`### ${board}\n\nNot compared: ${String(e.stderr || e.message).trim()}\n`);
      continue;
    }
  }
  parts.push(fs.readFileSync(md, 'utf8'));
}
const body = `${MARK}\n## Board changes\n\n${parts.join('\n')}\n<sub>pcbcraft diff, ${base.slice(0, 8)} → ${short}</sub>\n`;

if (env.PCBCRAFT_DRY) {
  console.log(body);
  console.log(`pictures in ${work}`);
  process.exit(0);
}

// The pictures onto their branch, a commit on top of what it holds.
const tree = path.join(work, 'branch');
try {
  git('fetch', '--depth=1', 'origin', `${BRANCH}:refs/remotes/origin/${BRANCH}`);
  git('worktree', 'add', '-B', BRANCH, tree, `origin/${BRANCH}`);
} catch {
  git('worktree', 'add', '--detach', tree);
  sh('git', ['checkout', '--orphan', BRANCH], { cwd: tree });
  sh('git', ['rm', '-rfq', '.'], { cwd: tree });
  fs.writeFileSync(path.join(tree, 'README.md'), 'Pictures of the boards changed in pull requests, written by pcbcraft diff (ci/board-diff.mjs).\n');
}
fs.cpSync(path.join(work, `pr-${number}`), path.join(tree, `pr-${number}`), { recursive: true });
sh('git', ['add', '-A'], { cwd: tree });
const who = ['-c', 'user.name=pcbcraft', '-c', 'user.email=pcbcraft@users.noreply'];
sh('git', [...who, 'commit', '-qm', `board pictures of #${number} at ${short}`, '--allow-empty'], { cwd: tree });
sh('git', ['push', '-q', 'origin', `HEAD:refs/heads/${BRANCH}`], { cwd: tree });

// The comment: written over when the request has one already.
const call = async (method, url, data) => {
  const r = await fetch(url, {
    method,
    headers: { Authorization: `token ${env.GITHUB_TOKEN}`, Accept: 'application/json', 'Content-Type': 'application/json' },
    body: data ? JSON.stringify(data) : undefined,
  });
  if (!r.ok) throw new Error(`${method} ${url}: ${r.status} ${await r.text()}`);
  return r.json();
};
const comments = await call('GET', `${api}/repos/${repo}/issues/${number}/comments?per_page=100&limit=50`);
const had = comments.find((c) => (c.body || '').includes(MARK));
if (had) await call('PATCH', `${api}/repos/${repo}/issues/comments/${had.id}`, { body });
else await call('POST', `${api}/repos/${repo}/issues/${number}/comments`, { body });
console.log(`board-diff: ${boards.length} board(s), comment ${had ? 'written over' : 'posted'} on #${number}`);
