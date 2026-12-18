import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import test from 'node:test';

const endpoint = process.env.LYNX_STATION_MCP_URL;
const token = process.env.LYNX_STATION_MCP_TOKEN;

test('local station supports authenticated discovery and job queries', {
  skip: !endpoint || !token ? 'Start the desktop MCP service and supply its URL and token' : false,
}, async () => {
  const url = new URL(endpoint);
  assert.equal(url.hostname, '127.0.0.1');
  const headers = { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream' };
  const initialize = {
    jsonrpc: '2.0',
    id: 1,
    method: 'initialize',
    params: { protocolVersion: '2025-11-25', capabilities: {}, clientInfo: { name: 'lynx-station-test', version: '1' } },
  };
  const request = (body) => fetch(url, {
    method: 'POST', headers, body: JSON.stringify(body), signal: AbortSignal.timeout(15000),
  });
  assert.equal((await request(initialize)).status, 401);
  headers.Authorization = 'Bearer ' + token;
  async function post(body) {
    const response = await request(body);
    assert.ok(response.ok, 'HTTP ' + response.status);
    const session = response.headers.get('mcp-session-id');
    if (session) headers['MCP-Session-Id'] = session;
    if (response.status === 202) return;
    if (response.headers.get('content-type')?.includes('application/json')) return response.json();
    const lines = (await response.text()).split(/\r?\n/);
    const event = lines.find((line) => /^data:\s*\{/.test(line));
    assert.ok(event, 'Expected a JSON-RPC result in the SSE response');
    return JSON.parse(event.slice(5));
  }
  try {
    const started = await post(initialize);
    assert.ok(started.result.capabilities.tools);
    assert.match(started.result.instructions, /lynx_boot_mode_guide/);
    headers['MCP-Protocol-Version'] = started.result.protocolVersion;
    await post({ jsonrpc: '2.0', method: 'notifications/initialized' });
    const reply = await post({ jsonrpc: '2.0', id: 2, method: 'tools/list' });
    assert.deepEqual(reply.result.tools.map((t) => t.name).sort(), [
      'lynx_backup', 'lynx_bind', 'lynx_bind_serial', 'lynx_boot_mode_guide', 'lynx_detect', 'lynx_flash', 'lynx_inspect',
      'lynx_job', 'lynx_partition_cancel', 'lynx_plan', 'lynx_ports', 'lynx_power', 'lynx_power_read', 'lynx_restore', 'lynx_serial_ports',
      'lynx_serial_read', 'lynx_serial_sessions', 'lynx_serial_write', 'lynx_verify', 'lynx_write',
    ]);
    const guide = reply.result.tools.find((tool) => tool.name === 'lynx_boot_mode_guide');
    const meter = reply.result.tools.find((tool) => tool.name === 'lynx_power_read');
    assert.equal(meter.annotations.readOnlyHint, true);
    assert.equal(meter.annotations.destructiveHint, false);
    assert.equal(meter.inputSchema.additionalProperties, false);
    assert.deepEqual(Object.keys(meter.inputSchema.properties).sort(), ['board', 'port', 'product']);
    assert.equal(guide.annotations.readOnlyHint, true);
    assert.equal(guide.annotations.destructiveHint, false);
    const call = (id, name, args) => post({ jsonrpc: '2.0', id, method: 'tools/call', params: { name, arguments: args } });
    const ports = await call(3, 'lynx_ports', {});
    const listing = JSON.parse(ports.result.content[0].text).ports;
    const shared = await call(13, 'lynx_serial_sessions', {});
    const sessions = JSON.parse(shared.result.content[0].text).sessions;
    assert.ok(Array.isArray(sessions));
    for (const session of sessions) {
      assert.ok(session.port && session.sessionId && session.baudRate);
      assert.ok(['read', 'readWrite'].includes(session.access));
      assert.ok(!Object.hasOwn(session, 'text'));
    }
    for (const name of ['lynx_write', 'lynx_restore']) {
      const tool = reply.result.tools.find((t) => t.name === name);
      assert.equal(tool.annotations.destructiveHint, true);
      assert.equal(tool.inputSchema.additionalProperties, false);
    }
    const invalidCalls = [
      ['lynx_power_read', { port: randomUUID(), product: randomUUID(), board: randomUUID() }],
      ['lynx_power_read', { port: randomUUID(), action: 'off', gpio: 4 }],
      ['lynx_serial_ports', { port: randomUUID(), product: randomUUID(), board: randomUUID() }],
      ['lynx_bind_serial', { target: {}, serial: 'COM0', agentSerial: true }],
      ['lynx_serial_read', { port: randomUUID(), sessionId: randomUUID() }],
      ['lynx_serial_write', { port: randomUUID(), sessionId: randomUUID(), access: 'readWrite' }],
      ['lynx_inspect', { port: randomUUID(), product: randomUUID(), storage: 'emmc-user' }],
      ['lynx_plan', { session_id: randomUUID(), image: 'x.img', partitions: ['p3'] }],
      ['lynx_backup', { plan_id: randomUUID(), output: '/tmp' }],
      ['lynx_write', { plan_id: randomUUID(), plan_sha256: '', backup_id: randomUUID(), acknowledged: true }],
      ['lynx_restore', { session_id: randomUUID(), backup_id: randomUUID(), lba: 0 }],
      ['lynx_verify', { job_id: 'a1-../bad' }],
      ['lynx_job', { job_id: 'a1-../bad' }],
      ['lynx_partition_cancel', { id: randomUUID() }],
    ];
    for (const [i, [name, args]] of invalidCalls.entries()) {
      const rejected = await call(i + 20, name, args);
      assert.ok(rejected.result?.isError || rejected.error, name);
    }
    assert.ok(listing);
    for (const port of Object.values(listing)) {
      assert.ok(Object.hasOwn(port, 'model') && Object.hasOwn(port, 'serial'));
      assert.equal(typeof port.physical, 'string');
      assert.equal(typeof port.agentSerial, 'boolean');
      assert.ok(Object.hasOwn(port, 'power'));
      for (const board of Object.values(port.boards).flat()) {
        assert.equal(typeof board.agentPowerRead, 'boolean');
        if (board.power?.agentControl) assert.equal(board.agentPowerRead, true);
      }
      if (port.serial !== null) {
        assert.ok(port.serial.port);
        assert.ok(['online', 'offline', 'unknown'].includes(port.serial.status));
      }
    }
    const rejectedPower = await call(12, 'lynx_power', {port:'missing-' + randomUUID(),action:'off'});
    assert.ok(rejectedPower.result?.isError || rejectedPower.error);
    const missing = await call(4, 'lynx_job', { id: 'missing-' + randomUUID() });
    assert.ok(missing.result?.isError || missing.error);
    const selections = [
      [{}, 'SKILL.md', /lynx_detect.*lynx_flash/s],
      [{ platform: 'rockchip' }, 'references/rockchip.md', /RK3576.*Repeat root password/s],
      [{ platform: 'allwinner' }, 'references/allwinner.md', /reboot efex.*T113s3-Pro/s],
      [{ platform: 'nxp' }, 'references/nxp.md', /i\.MX6ULL EVK.*uuu -lsusb/s],
      [{ platform: 'st' }, 'references/st.md', /STM32MP157x-DK2.*STM32CubeProgrammer/s],
      [{ platform: 'kendryte' }, 'references/kendryte.md', /msh \/>.*reboot_to_upgrade/s],
    ];
    for (const [index, [args, file, pattern]] of selections.entries()) {
      const answer = await call(5 + index, 'lynx_boot_mode_guide', args);
      assert.equal(answer.result?.isError, false);
      const doc = JSON.parse(answer.result.content[0].text);
      assert.equal(doc.name, 'enter-flash-mode');
      assert.equal(doc.relativePath, file);
      assert.equal(doc.eof, true);
      assert.match(doc.content, pattern);
    }
    const invalid = await call(11, 'lynx_boot_mode_guide', { platform: '../../workbench.sqlite' });
    assert.ok(invalid.result?.isError || invalid.error);
  } finally {
    if (headers['MCP-Session-Id']) {
      await fetch(url, { method: 'DELETE', headers, signal: AbortSignal.timeout(5000) });
    }
  }
});
