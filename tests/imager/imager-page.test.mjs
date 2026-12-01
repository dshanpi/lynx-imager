import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import ts from 'typescript';

const root = process.cwd();
const read = (relative) => fs.readFile(path.join(root, relative), 'utf8');

test('LYNX Imager exposes four visible steps and the flashing and MCP workspaces', async () => {
  const source = await read('src/Components/Imager/ImagerPage.tsx');
  const shell = await read('src/main.tsx');
  assert.match(shell, /aria-label="工作台导航"/);
  assert.match(source, /aria-label=\{platformOnly \? '添加烧录平台配置' : '单台烧录'\}/);
  assert.doesNotMatch(shell, /高级功能|<WorkbenchPage/);
  for (const page of ['单台烧录', '端口管理', '批量烧录', '烧录记录']) assert.ok(shell.includes(`'${page}'`));
  assert.match(shell, /MCP 接口/);
  assert.match(shell, /<FlashHome/);
  assert.match(source, /\['芯片厂商', '开发板', '系统镜像', '目标设备'\]/);
  assert.match(source, /aria-current=.*'step'/);
  assert.match(source, /aria-label=\{platformOnly \? '配置步骤' : '烧录步骤'\}/);
  assert.match(source, /if \(!choice\) return null/);
  assert.match(source, /useState<BasicStep>\(initialPlatform \? 2 : 1\)/);
  assert.match(source, /devicePicker=\{\s*step === 3/);
  assert.doesNotMatch(source, /下一步：确认烧写/);
});

test('LYNX light and dark use matching action and flash fills', async () => {
  const { Light, Dark } = JSON.parse(await read('src/Themes/configs/lynx.json')).variants;
  for (const role of ['accent', 'accentHover', 'accentText', 'flashProgress']) {
    assert.equal(Light.config[role], Dark.config[role], role);
  }
});

test('basic flow calls existing typed IPC boundaries', async () => {
  const source = await read('src/Components/Imager/ImagerPage.tsx');
  const observation = await read('src/Components/Imager/BasicTask.tsx');
  const result = await read('src/Components/Imager/V2Write.tsx');
  const catalog = await read('src/Components/Imager/BasicCatalog.tsx');
  assert.match(source, /workbench_list_devices/);
  assert.match(source, /workbench_start_flash/);
  assert.match(source, /imager_file_identity/);
  assert.match(source, /workbench_scan_flasher_devices/);
  assert.match(source, /workbench_firmware_prepare/);
  assert.match(source, /workbench_firmware_start/);
  assert.match(source, /!confirmed/);
  assert.match(source, /sameUsb\(fresh\.usb,\s*target\.usb\)/);
  assert.match(source, /files\.image\.sha256\s*!==\s*target\.files\.image\.sha256/);
  assert.match(catalog, /imager_firmware_catalog/);
  assert.match(catalog, /imager_stage_firmware/);
  assert.match(source, /workbench_firmware_download/);
  assert.match(observation, /workbench-task-event/);
  assert.match(observation, /workbench-flash-telemetry/);
  assert.match(observation, /workbench_list_tasks/);
  assert.match(observation, /taskId !== id/);
  assert.match(result, /physicalVerifyState/);
  assert.match(result, /bootVerifyState/);
  assert.doesNotMatch(source, /setInterval\(/);
});

async function basicPlan() {
  const source = await read('src/Components/Imager/BasicPlan.ts');
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext },
  });
  return import('data:text/javascript;base64,' + Buffer.from(outputText).toString('base64'));
}

test('the basic routes submit the native options for the selected vendor and storage', async () => {
  const { flashOptions } = await basicPlan();
  for (const vendor of ['nxp', 'st', 'kendryte'])
    assert.deepEqual(flashOptions('vendor', vendor, ''), { systemType: 'vendor' });
  assert.deepEqual(flashOptions('vendor', 'allwinner', ''), {
    systemType: 'vendor',
    mode: 'full_erase',
    verify: true,
    postFlashAction: 'reboot',
  });
  for (const route of ['mainline_emmc', 'mainline_nand'])
    assert.deepEqual(flashOptions(route, 'allwinner', '  /loader.fex  '), {
      systemType: 'mainline',
      mainlineRoute: route,
      loaderPath: '/loader.fex',
    });
  assert.deepEqual(flashOptions('mainline_spinor', 'allwinner', '/loader.fex'), {
    systemType: 'mainline',
    mainlineRoute: 'mainline_spinor',
    loaderPath: '/loader.fex',
    postFlashAction: 'reboot',
  });
  assert.deepEqual(flashOptions('rockchip_raw_emmc', 'rockchip', '/loader.bin'), {
    systemType: 'mainline',
    mainlineRoute: 'rockchip_raw_emmc',
    loaderPath: '/loader.bin',
    mode: 'full_erase',
    verify: true,
    postFlashAction: 'reboot',
  });
});

test('preflight resolves a single native USB binding and rejects ambiguous hub ports', async () => {
  const { uniqueUsbTarget } = await basicPlan();
  const dev = (key, flasherKind = 'openixcli') => ({ key, flasherKind });
  const full = dev('location:libusb:1:2.3');
  const more = dev('location:libusb:1:4.3');
  assert.equal(uniqueUsbTarget(full.key, 'openixcli', [full, more]), full);
  assert.equal(uniqueUsbTarget('location:libusb:1:3', 'openixcli', [full]), full);
  assert.throws(
    () => uniqueUsbTarget('location:libusb:1:3', 'openixcli', [full, more]),
    /多个物理端口/
  );
  assert.throws(() => uniqueUsbTarget(full.key, 'uuu', [full]), /未检测到/);
  assert.throws(
    () => uniqueUsbTarget('1:3', 'openrockcli', [dev('2:3', 'openrockcli')]),
    /未检测到/
  );
});

test('the product shell has no learning-center navigation', async () => {
  const source = await read('src/main.tsx');
  assert.doesNotMatch(source, /LearningCenterPage/);
  assert.doesNotMatch(source, /学习中心/);
  assert.match(source, /烧录系统/);
  assert.match(source, /MCP 接口/);
});

test('desktop metadata uses the LYNX Imager product identity', async () => {
  const [packageJson, tauriJson, html, cargoToml] = await Promise.all([
    read('package.json').then(JSON.parse),
    read('src-tauri/tauri.conf.json').then(JSON.parse),
    read('index.html'),
    read('src-tauri/Cargo.toml'),
  ]);
  assert.equal(packageJson.name, 'lynx-imager');
  assert.equal(tauriJson.productName, 'LYNX Imager');
  assert.match(html, /LYNX Imager/);
  assert.match(cargoToml, /name = "lynx-imager"/);
});
