import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { compileFunction } from 'node:vm';
import { createRequire } from 'node:module';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import ts from 'typescript';

// Render the real component with a committed task, without a WebView, approval IPC or input.
const path = new URL('../../src/Components/Imager/McpPartitionTask.tsx', import.meta.url);
const { outputText } = ts.transpileModule(await readFile(path, 'utf8'), {
  fileName: 'McpPartitionTask.tsx',
  compilerOptions: { module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.ReactJSX, target: ts.ScriptTarget.ES2022 },
});
const loadComponent = compileFunction(outputText, ['exports', 'require']);
const require = createRequire(import.meta.url);
const react = require('react');
function render(task) {
  const component = {};
  loadComponent(component, (name) => {
    if (name === 'react') {
      return { ...react, useState: (initial) => react.useState(initial === null ? task : initial) };
    }
    if (name === 'react/jsx-runtime') return require(name);
    if (name === '../../CoreUI') return { LynxIcon: () => null };
    if (name === './uiTest') return { useTestTask: () => {} };
    if (name === '../../Platform/IPC' || name === '../../Utils') return {};
    throw new Error('Unexpected import ' + name);
  });
  return renderToStaticMarkup(createElement(component.McpPartitionTask));
}
const pending = {
  job_id: 'test',
  transport: 'linux-ram',
  operation: 'write',
  key: 'internal-identity-do-not-render',
  target: { port: 'A1 test port', product: 'RK3576 eMMC' },
  status: 'AWAITING_CONFIRMATION',
  expires_at: Math.floor(Date.now() / 1000) + 300,
  pairing: { serial_port: 'COM117', cid_sha256: '1'.repeat(64), mbr_sha256: '2'.repeat(64) },
  backup_id: '3'.repeat(32),
  backup_path: 'offline-backup',
  image: 'openwrt.img.gz',
  source_sha256: '4'.repeat(64),
  confirmation_text: 'A1 COM117 35bf21',
  confirmation_sha256: '5'.repeat(64),
  ranges: { write: [{ name: 'p2' }, { name: 'p1' }], protect: [{ name: 'boot' }, { name: 'gap' }, { name: 'p3' }] },
};

test('RAM approval shows identity, backup, order and protected regions, initially disabled', () => {
  const html = render(pending);
  for (const text of ['role="dialog"', 'A1 test port', 'RK3576 eMMC', 'USB 8', 'COM117',
    pending.pairing.cid_sha256, pending.pairing.mbr_sha256, pending.backup_id, pending.backup_path,
    pending.image, pending.source_sha256, pending.confirmation_text, 'p2 → p1', '引导区、间隙、p3', '可写配置', '拒绝']) {
    assert.ok(html.includes(text), text);
  }
  assert.match(html, /<button[^>]*disabled=""[^>]*>确认写入/);
  assert.doesNotMatch(html, /checked=""|internal-identity-do-not-render/);
});

test('recovery presents only touched ranges and a distinct disabled confirmation', () => {
  const html = render({ ...pending, operation: 'restore', image: null, source_sha256: '',
    ranges: { write: [{name: 'p2'}], protect: [{name: 'boot'}, {name: 'p1'}, {name: 'gap'}, {name: 'p3'}] } });
  assert.match(html, /恢复 <b>p2<\/b>/);
  assert.match(html, /引导区、p1、间隙、p3/);
  assert.match(html, /<button[^>]*disabled=""[^>]*>确认恢复/);
  assert.doesNotMatch(html, /确认写入|openwrt\.img/);
});

test('no RAM review outside an active RAM request', () => {
  for (const status of ['RUNNING', 'IDLE', 'CANCELLED', 'SUCCEEDED']) {
    assert.doesNotMatch(render({ ...pending, status }), /role="dialog"|确认写入|确认恢复/);
  }
  assert.doesNotMatch(render({ ...pending, transport: 'linux-ro', status: 'IDLE' }), /role="dialog"/);
});

test('R6 enrollment is visibly separate from backup and write, unchecked and disabled', () => {
  const authorization = { can_remember: true, key_spki_sha256: '9'.repeat(64), reason: 'not_enrolled' };
  const task = { ...pending, operation: 'preauthorize', image: null, source_sha256: null, authorization };
  const html = render(task);
  for (const text of ['role="dialog"', '提前授权', '本次只保存授权，不写入设备', 'p2 → p1', '保留 引导区、间隙、p3',
    '可写配置', '恢复仍需确认', '撤销', authorization.key_spki_sha256, pending.pairing.cid_sha256,
    pending.pairing.mbr_sha256, pending.confirmation_text]) assert.ok(html.includes(text), text);
  assert.match(html, /<button[^>]*disabled=""[^>]*>确认并记住授权/);
  assert.match(html, /USB 8 授权 · COM117 · Linux RAM 维护/);
  assert.doesNotMatch(html, /COM114/);
  assert.equal(html.match(/type="checkbox"/g).length, 1);
  assert.doesNotMatch(html, /checked=""|备份编号|备份文件夹|offline-backup|确认写入/);
  assert.match(render({ ...task, authorization: { ...authorization, reason: 'scope_mismatch' } }), /替换之前/);
});

test('R5 offers an unchecked opt-in only on eligible local updates', () => {
  const authorization = { can_remember: true, key_spki_sha256: '9'.repeat(64), reason: 'not_enrolled' };
  const html = render({ ...pending, authorization });
  assert.match(html, /记住这块 A1 的保数据升级授权/);
  assert.ok(html.includes(authorization.key_spki_sha256));
  assert.equal(html.match(/type="checkbox"/g).length, 2);
  assert.doesNotMatch(html, /checked=""/);
  assert.match(render({ ...pending, authorization: { ...authorization, reason: 'scope_mismatch' } }), /替换之前/);
  for (const override of [{ operation: 'restore' }, { status: 'RUNNING' }, { transport: 'linux-ro' },
    { authorization: undefined }, { authorization: { can_remember: false, reason: 'invalid_record' } }]) {
    assert.doesNotMatch(render({ ...pending, authorization, ...override }), /记住这块/);
  }
});
