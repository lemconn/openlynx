import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { existsSync } from 'node:fs';
import { copyFile, mkdir, readFile, writeFile } from 'node:fs/promises';
import http from 'node:http';
import type { AddressInfo } from 'node:net';
import { join } from 'node:path';
import { test } from 'node:test';
import { binary, freePort, gatewayEnvironment, request, withTempDir } from './harness.ts';

const releaseAssets = [
  'openlynx-linux-x86_64',
  'openlynx-linux-x86_64-musl',
  'openlynx-linux-aarch64',
  'openlynx-linux-aarch64-musl',
  'openlynx-macos-x86_64',
  'openlynx-macos-aarch64',
  'openlynx-windows-x86_64.exe',
  'openlynx-windows-arm64.exe',
];

test('an interrupted piped Unix installer leaves the install directory untouched', {
  skip: process.platform === 'win32',
}, async () => {
  const script = await readFile(new URL('../../scripts/install.sh', import.meta.url), 'utf8');
  const lastLine = script.trimEnd().lastIndexOf('\n') + 1;
  await withTempDir('openlynx-install', async dir => {
    const destination = join(dir, 'bin');
    // Keep a regression from making real release downloads.
    await writeFile(join(dir, 'curl'), '#!/bin/sh\nexit 1\n', { mode: 0o755 });
    const result = spawnSync('sh', [], {
      input: script.slice(0, lastLine),
      env: {
        ...process.env, PATH: dir + ':' + process.env.PATH,
        OPENLYNX_INSTALL_DIR: destination, DRY_RUN: '0', VERSION: '2.0.0',
      },
      timeout: 5000,
    });
    assert.ifError(result.error);
    assert.equal(existsSync(destination), false);
  });
});

test('openlynx upgrade verifies SHA-256, replaces the binary, and restarts a running background gateway', async () => {
  await withTempDir('openlynx-upgrade', async dir => {
    const binDir = join(dir, 'bin');
    await mkdir(binDir, { recursive: true });
    const exeName = process.platform === 'win32' ? 'openlynx.exe' : 'openlynx';
    const installed = join(binDir, exeName);
    await copyFile(binary, installed);

    const versionCheck = spawnSync(installed, ['--version'], { encoding: 'utf8', timeout: 10_000 });
    assert.equal(versionCheck.status, 0, versionCheck.stderr);
    const subcommandVersion = spawnSync(installed, ['version'], { encoding: 'utf8', timeout: 10_000 });
    assert.equal(subcommandVersion.status, 0, subcommandVersion.stderr);
    assert.equal(subcommandVersion.stdout.trim(), versionCheck.stdout.trim());
    assert.match(subcommandVersion.stdout.trim(), /^openlynx \d+\.\d+\.\d+ \([a-z0-9_]+\/[a-z0-9_-]+\)$/);
    const currentVersion = versionCheck.stdout.trim().split(/\s+/)[1]!;

    const originalBytes = await readFile(installed);
    const originalSha = createHash('sha256').update(originalBytes).digest('hex');
    const mockScript = Buffer.from('#!/bin/sh\necho "openlynx 99.0.1"\n', 'utf8');
    const mockSha = createHash('sha256').update(mockScript).digest('hex');

    let latestTag = 'v99.0.0';
    let serveWrongHash = false;

    const server = http.createServer((req, res) => {
      const url = req.url ?? '/';
      if (url === '/latest') {
        res.writeHead(302, { Location: `/tag/${latestTag}` });
        res.end();
        return;
      }
      if (url.startsWith('/tag/')) {
        res.writeHead(200, { 'Content-Type': 'text/plain' });
        res.end(url);
        return;
      }
      if (url === '/download/v99.0.0/SHA256SUMS.txt') {
        const digest = serveWrongHash ? '0'.repeat(64) : originalSha;
        res.writeHead(200, { 'Content-Type': 'text/plain' });
        res.end(releaseAssets.map(name => `${digest}  ${name}`).join('\n') + '\n');
        return;
      }
      if (url.startsWith('/download/v99.0.0/openlynx-')) {
        res.writeHead(200, { 'Content-Type': 'application/octet-stream' });
        res.end(originalBytes);
        return;
      }
      if (url === '/download/v99.0.1/SHA256SUMS.txt') {
        res.writeHead(200, { 'Content-Type': 'text/plain' });
        res.end(releaseAssets.map(name => `${mockSha}  ${name}`).join('\n') + '\n');
        return;
      }
      if (url.startsWith('/download/v99.0.1/openlynx-')) {
        res.writeHead(200, { 'Content-Type': 'application/octet-stream' });
        res.end(mockScript);
        return;
      }
      res.writeHead(404);
      res.end('not found');
    });

    server.listen(0, '127.0.0.1');
    await once(server, 'listening');
    const mockPort = (server.address() as AddressInfo).port;
    const baseUrl = `http://127.0.0.1:${mockPort}`;
    const env = gatewayEnvironment(dir, { OPENLYNX_RELEASE_BASE_URL: baseUrl });
    const runInstalled = (args: string[], timeoutMs = 20_000) =>
      new Promise<{ status: number | null; stdout: string; stderr: string }>((resolve, reject) => {
        const child = spawn(installed, args, { env, stdio: ['ignore', 'pipe', 'pipe'] });
        let stdout = '';
        let stderr = '';
        child.stdout.on('data', chunk => { stdout += chunk; });
        child.stderr.on('data', chunk => { stderr += chunk; });
        const timer = setTimeout(() => {
          child.kill('SIGKILL');
          reject(new Error(`Timed out running ${args.join(' ')}: ${stderr}`));
        }, timeoutMs);
        child.on('error', err => { clearTimeout(timer); reject(err); });
        child.on('close', status => { clearTimeout(timer); resolve({ status, stdout, stderr }); });
      });

    try {
      const port = await freePort();
      const started = await runInstalled(['start', '--listen', `127.0.0.1:${port}`]);
      assert.equal(started.status, 0, started.stderr);

      const runtimePath = join(dir, '.openlynx', 'run', 'openlynx.json');
      const beforeRuntime = JSON.parse(await readFile(runtimePath, 'utf8')) as { pid: number };

      const createdKey = await request(port, 'POST', '/console/api/v1/keys', { id: 'upgrade-key' }, { expect: 201 });
      assert.equal(createdKey.id, 'upgrade-key');

      for (const alias of ['upgrade', 'update']) {
        const check = await runInstalled([alias, '--check']);
        assert.equal(check.status, 0, check.stderr);
        assert.match(check.stdout, /Current version: v/);
        assert.match(check.stdout, /Checking for updates\.\.\./);
        assert.match(check.stdout, /Latest version: v99\.0\.0/);
      }
      assert.equal(JSON.parse(await readFile(runtimePath, 'utf8')).pid, beforeRuntime.pid);

      serveWrongHash = true;
      const badHash = await runInstalled(['upgrade']);
      assert.notEqual(badHash.status, 0);
      assert.match(badHash.stderr, /SHA-256 verification failed/);
      assert.doesNotMatch(badHash.stdout, /Verified SHA-256 checksum/);
      assert.doesNotMatch(badHash.stdout, /Installing v99\.0\.0/);
      assert.equal(JSON.parse(await readFile(runtimePath, 'utf8')).pid, beforeRuntime.pid);

      serveWrongHash = false;
      const upgraded = await runInstalled(['upgrade']);
      assert.equal(upgraded.status, 0, upgraded.stderr);
      assert.match(upgraded.stdout, /Current version: v/);
      assert.match(upgraded.stdout, /Checking for updates\.\.\./);
      assert.match(upgraded.stdout, /Found new version: v99\.0\.0/);
      assert.match(upgraded.stdout, /Downloading openlynx-/);
      assert.match(upgraded.stdout, /Downloaded openlynx-.*\(.*\)/);
      assert.match(upgraded.stdout, /Verified SHA-256 checksum/);
      assert.match(upgraded.stdout, /Installing v99\.0\.0\.\.\./);
      assert.match(upgraded.stdout, /Restarting background gateway\.\.\./);
      assert.match(upgraded.stdout, /Upgraded OpenLynx from .* to v99\.0\.0/);
      assert.match(upgraded.stdout, /Restarted background gateway/);

      const afterRuntime = JSON.parse(await readFile(runtimePath, 'utf8')) as { pid: number; listen: string };
      assert.notEqual(afterRuntime.pid, beforeRuntime.pid);
      assert.equal(afterRuntime.listen, `127.0.0.1:${port}`);

      const revealed = await request(port, 'POST', '/console/api/v1/key-secret', { id: 'upgrade-key' });
      assert.equal(revealed.id, 'upgrade-key');

      latestTag = `v${currentVersion}`;
      const upToDate = await runInstalled(['upgrade', '--check']);
      assert.equal(upToDate.status, 0, upToDate.stderr);
      assert.match(upToDate.stdout, /Current version: v/);
      assert.match(upToDate.stdout, /Checking for updates\.\.\./);
      assert.match(upToDate.stdout, /up to date/i);

      const stopped = await runInstalled(['stop']);
      assert.equal(stopped.status, 0, stopped.stderr);

      if (process.platform !== 'win32') {
        const pinned = await runInstalled(['upgrade', '--version', '99.0.1']);
        assert.equal(pinned.status, 0, pinned.stderr);
        assert.match(pinned.stdout, /Current version: v/);
        assert.match(pinned.stdout, /Target version: v99\.0\.1/);
        assert.match(pinned.stdout, /Upgraded OpenLynx from .* to v99\.0\.1/);

        const replacedVersion = await runInstalled(['--version'], 5000);
        assert.equal(replacedVersion.status, 0, replacedVersion.stderr);
        assert.equal(replacedVersion.stdout.trim(), 'openlynx 99.0.1');
      }
    } finally {
      await runInstalled(['stop'], 10_000).catch(() => {});
      await new Promise<void>((done, fail) => server.close(err => (err ? fail(err) : done())));
    }
  });
});
