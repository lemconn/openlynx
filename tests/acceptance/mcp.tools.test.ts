import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { readdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { test } from 'node:test';
import { freePort, raw, request, RESULT, REVISION, UPSTREAM, VENDOR_KEY, waitReady, withFixtureUpstream, withGateway, withTempDir } from './harness.ts';

const client = 'mcp-client-sensitive-marker';
type Call = { method?: string; name?: string; server?: string; key?: string | null; cursor?: string; progressToken?: string | number | null };

function rpc(port: number, { method = 'tools/call', name = 'read', server = 'one', key = client, cursor, progressToken = 'smoke-progress' }: Call = {}) {
  const headers: Record<string, string> = { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream',
    'MCP-Protocol-Version': REVISION, 'Mcp-Method': method };
  if (key !== null) headers.Authorization = 'Bearer ' + key;
  if (method === 'tools/call') headers['Mcp-Name'] = name;
  const meta = { 'io.modelcontextprotocol/protocolVersion': REVISION, 'io.modelcontextprotocol/clientCapabilities': {},
    'io.modelcontextprotocol/clientInfo': { name: 'openlynx-smoke', version: '1' }, progressToken: progressToken ?? undefined };
  const params = { _meta: meta, ...(method === 'tools/call' ? { name, arguments: { query: 'smoke' } } : {}), cursor };
  return raw(port, 'POST', '/mcp/' + server, { jsonrpc: '2.0', id: 7, method, params }, headers);
}

test('MCP discovery, tool authorization and progress share a gateway with LLM requests', async () => {
  await withTempDir('openlynx-mcp', dir => withFixtureUpstream(async upstream => {
    const config = join(dir, 'personal.yaml');
    const stdioScript = join(dir, 'stdio-mcp.mjs');
    await writeFile(stdioScript, `
import readline from 'node:readline';
const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
const send = (msg) => process.stdout.write(JSON.stringify(msg) + '\\n');
rl.on('line', (line) => {
  if (!line.trim()) return;
  const req = JSON.parse(line);
  if (req.method === 'initialize') {
    return send({
      jsonrpc: '2.0', id: req.id,
      result: { protocolVersion: '2025-11-25', capabilities: { tools: {} }, serverInfo: { name: 'stdio-fixture', version: '1' } }
    });
  }
  if (req.method === 'notifications/initialized' || req.method === 'notifications/cancelled') return;
  if (req.method === 'tools/list') {
    return send({
      jsonrpc: '2.0', id: req.id,
      result: {
        tools: [
          { name: 'read', inputSchema: { type: 'object', properties: { query: { type: 'string' } } } },
          { name: 'stream', inputSchema: { type: 'object', properties: { query: { type: 'string' } } } },
          { name: 'hidden', inputSchema: { type: 'object' } }
        ]
      }
    });
  }
  if (req.method === 'tools/call') {
    const token = req.params?._meta?.progressToken;
    if (token !== undefined) {
      send({ jsonrpc: '2.0', method: 'notifications/progress', params: { progressToken: token, progress: 1 } });
      send({ jsonrpc: '2.0', method: 'notifications/progress', params: { progressToken: token, progress: 2 } });
    }
    return send({
      jsonrpc: '2.0', id: req.id,
      result: {
        content: [{ type: 'text', text: 'stdio-ok' }],
        structuredContent: {
          pid: process.pid,
          cwd: process.cwd(),
          token: process.env.STDIO_TOKEN || null,
          leakedClientKey: process.env.OPENLYNX_CLIENT_KEY !== undefined
        }
      }
    });
  }
});
`);
    const port = await freePort();
    const args = ['--config', config, '--listen', `127.0.0.1:${port}`];
    const envKey = 'mcp-environment-client-marker';
    const env = { TEST_MCP_TOKEN: UPSTREAM, OPENLYNX_CLIENT_KEY: envKey, TEST_LLM_KEY: VENDOR_KEY, RUST_LOG: 'debug,rmcp=trace' };
    const mcps = `mcps:
  - id: one
    url: ${upstream.url}/one
    api_key: env.TEST_MCP_TOKEN
    allowed_tools: [read]
  - id: two
    url: ${upstream.url}/no-token
    allowed_tools: [read, stream]
  - id: local
    command: ${JSON.stringify(process.execPath)}
    args: [${JSON.stringify(stdioScript)}]
    cwd: ${JSON.stringify(dir)}
    env:
      STDIO_TOKEN: env.TEST_MCP_TOKEN
    allowed_tools: [read, stream]
`;
    await writeFile(config, mcps);
    await withGateway(dir, 'environment-key', args, async () => {
      await waitReady(port);
      assert.deepEqual((await request(port, 'GET', '/')).endpoints, { mcp: '/mcp/{id}' });
      assert.equal((await rpc(port, { key: envKey })).status, 200);
      assert.equal((await rpc(port, { key: null })).status, 401);
      assert.deepEqual((await request(port, 'GET', '/v1/models', undefined, { key: envKey })).data, []);
    }, env);
    await writeFile(config, mcps + `models:
  - id: public
    api_base: ${upstream.url}/v1/chat/completions
    api_key: env.TEST_LLM_KEY
keys: [{id: client, key: ${client}}]
`);
    await withGateway(dir, 'explicit-key', args, async () => {
      await waitReady(port);
      const prompt = { model: 'public', messages: [{ role: 'user', content: 'hello' }] };
      const chat = await request(port, 'POST', '/v1/chat/completions', prompt, { key: client });
      assert.equal(chat.choices[0].message.content, '/v1/chat/completions');
      for (const key of [envKey, UPSTREAM]) {
        await request(port, 'POST', '/v1/chat/completions', prompt, { key, expect: 401 });
        assert.equal((await rpc(port, { key })).status, 401);
      }
      for (const [server, allowed] of Object.entries({ one: ['read'], two: ['read', 'stream'] })) {
        const list = await rpc(port, { method: 'tools/list', server, cursor: 'next-page' });
        assert.equal(list.status, 200);
        assert.deepEqual(JSON.parse(list.body.toString()).result.tools.map((tool: {name: string}) => tool.name), allowed);
        const call = await rpc(port, { server });
        assert.equal(call.status, 200);
        assert.deepEqual(JSON.parse(call.body.toString()).result.structuredContent, [1, 2]);
      }
      const before = upstream.calls.slice();
      assert.equal((await rpc(port, { server: 'one', name: 'stream' })).status, 403);
      assert.equal((await rpc(port, { server: 'two', name: 'hidden' })).status, 403);
      assert.equal((await rpc(port, { server: 'local', name: 'hidden' })).status, 403);
      assert.equal((await rpc(port, { server: 'missing' })).status, 404);
      assert.deepEqual(upstream.calls, before);

      // Verify local stdio MCP: allowlist filtering, resident PID reuse, env isolation & progress SSE
      const localList = await rpc(port, { method: 'tools/list', server: 'local' });
      assert.equal(localList.status, 200);
      assert.deepEqual(JSON.parse(localList.body.toString()).result.tools.map((t: {name: string}) => t.name), ['read', 'stream']);
      const localFirst = await rpc(port, { server: 'local', name: 'read', progressToken: null });
      assert.equal(localFirst.status, 200);
      const localFirstData = JSON.parse(localFirst.body.toString()).result.structuredContent;
      assert.equal(localFirstData.token, UPSTREAM);
      assert.equal(localFirstData.leakedClientKey, false);
      const localSecond = await rpc(port, { server: 'local', name: 'read', progressToken: null });
      assert.equal(JSON.parse(localSecond.body.toString()).result.structuredContent.pid, localFirstData.pid);
      const localStream = await rpc(port, { method: 'tools/call', progressToken: 'stdio-progress', server: 'local', name: 'stream' });
      assert.equal(localStream.status, 200);
      const localEvents = localStream.body.toString().split(/\r?\n/).filter(l => l.startsWith('data: ')).map(l => JSON.parse(l.slice(6)));
      assert.deepEqual(localEvents.slice(0, -1).map(e => [e.method, e.params.progressToken, e.params.progress]),
        [['notifications/progress', 'stdio-progress', 1], ['notifications/progress', 'stdio-progress', 2]]);
      for (const [method, progressToken] of [['tools/call', 'client-call'], ['tools/list', 37], ['tools/call', null]] as const) {
        const reply = await rpc(port, { method, progressToken, server: 'two', name: 'stream', cursor: method === 'tools/list' ? 'progress-page' : undefined });
        assert.equal(reply.status, 200);
        const body = reply.body.toString();
        const events = reply.headers['content-type']?.includes('text/event-stream')
          ? body.split(/\r?\n/).filter(line => line.startsWith('data: ')).map(line => JSON.parse(line.slice(6))) : [JSON.parse(body)];
        assert.equal(events.at(-1).id, 7);
        assert.ok('result' in events.at(-1));
        assert.deepEqual(events.slice(0, -1).map(event => [event.method, event.params.progressToken, event.params.progress]),
          progressToken === null ? [] : [['notifications/progress', progressToken, 1], ['notifications/progress', progressToken, 2]]);
      }
    }, env);
    assert.ok(!existsSync(join(dir, '.openlynx')));
    for (const name of (await readdir(dir)).filter(name => name.endsWith('.log'))) {
      const output = await readFile(join(dir, name), 'utf8');
      for (const secret of [client, envKey, UPSTREAM, RESULT]) assert.ok(!output.includes(secret));
    }
  }));
});
