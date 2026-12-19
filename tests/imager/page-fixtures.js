// In-memory IPC for browser interaction tests. Loaded into an isolated test context only.
mockWindows('main');
mockConvertFileSrc('windows');
const qa = (window.pageFixture = {
  calls: [],
  tasks: [],
  providers: [],
  policies: [],
  devices: [],
  usb: [],
  nextFile: null,
  failRecords: false,
  failDiagnostics: false,
  failSettings: false,
  stationEndpoint: null,
  mcpStartupPort: JSON.parse(sessionStorage.qaMcpStartupPort ?? 'null'),
  mcpManualPort: JSON.parse(sessionStorage.qaMcpManualPort ?? 'null'),
  cleanupDays: JSON.parse(sessionStorage.qaCleanupDays ?? 'null'),
  cleanupSince: Number(sessionStorage.qaCleanupSince),
  historyClearedAt: Number(sessionStorage.qaHistoryClearedAt) || null,
  stationToken: null,
  mockToken: () => sessionStorage.qaMcpGeneration
    ? 'qa-rotated-' + sessionStorage.qaMcpGeneration : 'qa-test-token-18766',
  stationLanEnabled: sessionStorage.qaMcpLanEnabled === 'true',
  stationLanEndpoint: null,
  stationRecipes: {},
  stationPorts: {},
  onlinePorts: [],
  stationBusy: [],
  stationReserved: [],
  stationCandidates: {},
  deviceChoices: {},
  deviceFlashGrants: [],
  stationBatch: null,
  batchCapacity: Number(sessionStorage.qaBatchCapacity ?? 50),
  agentJobs: [],
});
if (sessionStorage.qaBoard) qa.devices = [JSON.parse(sessionStorage.qaBoard)];
function recordSinglePort(key, name, recipe) {
  const base = recipe.name;
  for (let suffix = 2; qa.stationRecipes[recipe.name]; suffix++) {
    const stored = qa.stationRecipes[recipe.name];
    if (stored.model === recipe.model && stored.kind === recipe.kind && stored.image === recipe.image
        && JSON.stringify(stored.options) === JSON.stringify(recipe.options)) break;
    recipe.name = base + ' (' + suffix + ')';
  }
  qa.stationRecipes[recipe.name] = recipe;
  const existing = qa.stationPorts[name];
  if (existing) {
    if (existing.physical === key && !existing.routes[recipe.name]) {
      const sameChip = recipe.kind !== 'card' && [...Object.keys(existing.routes), ...Object.keys(existing.observedRoutes ?? {})].some(n => {
        const bound = qa.stationRecipes[n];
        return bound && bound.kind === recipe.kind && (bound.chipModel ?? bound.model) === (recipe.chipModel ?? recipe.model);
      });
      if (sameChip) {
        existing.routes[recipe.name] = key;
        for (const [n, binding] of Object.entries(existing.observedRoutes ?? {})) {
          const saved = qa.stationRecipes[n];
          if (saved && saved.kind === recipe.kind && (saved.chipModel ?? saved.model) === (recipe.chipModel ?? recipe.model)) {
            existing.routes[n] = binding;
            delete existing.observedRoutes[n];
          }
        }
      } else {
        (existing.observedRoutes ??= {})[recipe.name] = key;
      }
    }
    return;
  }
  qa.stationPorts[name] = { physical: key, routes: { [recipe.name]: key }, selected: recipe.name,
    enabled: true, agentFlash: recipe.kind === 'card', agentBind: false };
}
mockIPC(
  async (cmd, args) => {
    qa.calls.push(cmd);
    switch (cmd) {
      case 'station_online_ports':
        if (qa.onlineReadError) throw Error('无法枚举 USB 设备');
        return qa.onlinePorts;
      case 'station_state': {
        if (qa.stationReadError) throw Error('无法读取本机服务');
        if (qa.singleFlash && qa.tasks.some(t => t.taskId === 'qa-flash' && t.status === 'success')) {
          const { singlePort: port, options, firmwarePath, deviceId } = qa.singleFlash;
          const recipe = { name: port.model + ' · ' + port.medium, model: port.model, chipModel: port.chipModel, medium: port.medium,
            kind: qa.usb.find(d => d.key === port.key)?.flasherKind, image: firmwarePath, deviceId, options };
          recordSinglePort(port.key, 'USB 端口 ' + port.key, recipe);
          qa.singleFlash = null;
        }
        for (const port of Object.values(qa.stationPorts)) {
          port.boards ??= {};
          for (const product of new Set([...Object.keys(port.routes), port.selected])) {
            port.boards[product] ??= [{ id: crypto.randomUUID(), name: '板 1', serial: null, power: null }];
          }
        }
        const snapshot = { recipes: qa.stationRecipes, ports: qa.stationPorts, reservedPorts: qa.stationReserved,
          busy: qa.stationBusy, lastProduct: qa.lastProduct ?? '', batch: qa.stationBatch, batchCapacity: qa.batchCapacity,
          endpoint: qa.stationEndpoint, token: qa.stationToken, lanEnabled: qa.stationLanEnabled,
          powerControlEnabled: qa.powerControlEnabled ?? false, deviceFlashGrants: qa.deviceFlashGrants,
          mcpStartupPort: qa.mcpStartupPort, mcpManualPort: qa.mcpManualPort,
          mcpStartupError: null, historyCleanupDays: qa.cleanupDays,
          lanEndpoint: qa.stationLanEndpoint, lanError: null };
        if (qa.holdNextSnapshot) {
          qa.holdNextSnapshot = false;
          await new Promise(resolve => { qa.releaseSnapshot = resolve; });
        }
        return snapshot;
      }
      case 'station_recipe':
        if (args.createOnly && Object.hasOwn(qa.stationRecipes, args.recipe.name))
          throw Error('已有同名配置');
        qa.stationRecipes[args.recipe.name] = args.recipe;
        return;
      case 'station_scan':
        return qa.stationCandidates[args.recipe] ?? [];
      case 'station_device_scan':
        return qa.deviceChoices[args.product] ?? [];
      case 'station_device_grant':
        qa.deviceFlashGrants = qa.deviceFlashGrants.filter(name => name !== args.recipe.name);
        if (args.enabled) qa.deviceFlashGrants.push(args.recipe.name);
        return;
      case 'station_device_flash':
        qa.deviceSubmission = args;
        return 'qa-model-job';
      case 'station_recent_single_ports':
        return qa.recentSinglePorts ?? [];
      case 'hardware_safety_status':
        return { busy: qa.stationBusy.length > 0, activities: qa.stationBusy };
      case 'station_set_history_cleanup':
        if (qa.cleanupDays !== args.days) {
          sessionStorage.qaCleanupSince = qa.cleanupSince = Date.now();
          sessionStorage.qaCleanupDays = JSON.stringify(qa.cleanupDays = args.days);
        }
        return;
      case 'station_run_due_history_cleanup':
        if (qa.cleanupDays && Date.now() - qa.cleanupSince >= qa.cleanupDays * 86_400_000
            && !qa.stationBusy.length && !qa.stationBatch) {
          qa.stationJobs = []; qa.agentJobs = [];
          qa.tasks = qa.tasks.filter(task => !['flash','workflow'].includes(task.kind));
          sessionStorage.qaCleanupSince = qa.cleanupSince = Date.now();
          sessionStorage.qaHistoryClearedAt = qa.historyClearedAt = qa.cleanupSince;
        }
        return qa.historyClearedAt;
      case 'station_clear_user_data':
        if (qa.stationBusy.length || qa.stationBatch) throw Error('请等待当前任务结束');
        if (args.scope !== 'ports') {
          qa.stationJobs = []; qa.agentJobs = []; qa.tasks = []; qa.recentSinglePorts = [];
        }
        if (args.scope !== 'history') qa.stationPorts = {};
        if (args.scope === 'all') qa.stationRecipes = {};
        return;
      case 'station_port': {
        const { name, recipe, binding, enabled, agentFlash, agentBind, agentSerial, createOnly, additionalRecipes = [] } = args.setup;
        if (qa.stationBusy.includes(name) || qa.stationReserved.includes(name)) throw Error('端口正在使用');
        const existing = qa.stationPorts[name];
        if (createOnly && existing) throw Error('已有同名 USB 口');
        const candidate = qa.stationCandidates[recipe]?.find(c => c.key === binding);
        if (!candidate && existing?.routes[recipe] !== binding && existing?.observedRoutes?.[recipe] !== binding) throw Error('接口已断开');
        const physical = candidate?.physical ?? existing?.physical;
        if (existing?.physical && existing.physical !== physical) throw Error('请选择原来的 USB 口');
        qa.stationPorts[name] = {
          ...existing, physical, selected: recipe, routes: { ...existing?.routes, [recipe]: binding },
          enabled, agentFlash, agentBind, agentSerial,
        };
        if (qa.stationPorts[name].observedRoutes) delete qa.stationPorts[name].observedRoutes[recipe];
        for (const extra of additionalRecipes) {
          const port = qa.stationPorts[name];
          port.routes[extra] = port.routes[extra] ?? port.observedRoutes?.[extra] ?? binding;
          if (port.observedRoutes) delete port.observedRoutes[extra];
        }
        return;
      }
      case 'station_port_select': {
        const port = qa.stationPorts[args.name];
        if (!port?.routes[args.recipe]) throw Error('配置未绑定');
        port.selected = args.recipe;
        return;
      }
      case 'station_port_enabled': {
        if (qa.stationBusy.includes(args.name) || qa.stationReserved.includes(args.name)) throw Error('端口正在使用');
        const port = qa.stationPorts[args.name];
        if (!port) throw Error('未知端口');
        port.enabled = args.enabled;
        return;
      }
      case 'station_debug_board': {
        const group = qa.stationPorts[args.name].boards[args.product];
        if (args.remove) group.splice(group.findIndex(b => b.id === args.remove), 1);
        else group.push({id: crypto.randomUUID(), name: args.label, serial: null, power: null});
        return;
      }
      case 'station_bind_serial':
        qa.stationPorts[args.name].boards[args.target.product].find(b => b.id === args.target.board).serial = args.serial;
        return;
      case 'station_set_power_control':
        if (qa.powerPreferenceGate) await qa.powerPreferenceGate;
        if (qa.powerPreferenceError) throw Error(qa.powerPreferenceError);
        qa.powerControlEnabled = args.enabled;
        return;
      case 'station_power_controllers':
        if (!qa.powerControlEnabled) throw Error('电源控制已关闭');
        qa.powerScans = (qa.powerScans ?? 0) + 1;
        return qa.powerDevices ?? [];
      case 'station_bind_power': {
        const board = qa.stationPorts[args.name].boards[args.target.product].find(b => b.id === args.target.board);
        board.power = args.binding;
        board.agentPowerReadOnly = args.readOnly?.enabled ?? false;
        return;
      }
      case 'station_power':
        (qa.powerCommands ??= []).push({name:args.name,target:args.target,action:args.action,expected:args.expected});
        if (qa.powerCommandGate) await qa.powerCommandGate;
        return;
      case 'station_forget':
        if (qa.stationBusy.includes(args.name) || qa.stationReserved.includes(args.name)) throw Error('端口正在使用');
        delete qa.stationPorts[args.name];
        return;
      case 'station_batch_start':
        qa.lastProduct = args.recipe;
        qa.stationBatch = {
          id: 'batch-qa', recipe: args.recipe, accepting: true, ready: false, message: '',
          slots: Object.fromEntries(Array.from({ length: qa.batchCapacity }, (_, index) => [
            '工位 ' + String(index + 1).padStart(2, '0'),
            { binding: '', status: 'waiting', progress: null, detail: '' },
          ])),
        };
        return qa.stationBatch.id;
      case 'station_batch_expand':
        for (let number = qa.batchCapacity + 1; qa.stationBatch && number <= args.slots; number++) {
          qa.stationBatch.slots['工位 ' + String(number).padStart(2, '0')] =
            { binding: '', status: 'waiting', progress: null, detail: '' };
        }
        qa.batchCapacity = Math.max(qa.batchCapacity, args.slots);
        sessionStorage.qaBatchCapacity = String(qa.batchCapacity);
        return;
      case 'station_batch_reduce': {
        if (qa.batchCapacity === args.slots) return;
        if (qa.batchCapacity !== args.expectedSlots || args.slots < 1 || args.slots >= qa.batchCapacity)
          throw Error('烧录位总数已变化，请重新确认数量');
        const removed = Object.keys(qa.stationBatch?.slots ?? {}).filter(name => Number(name.split(' ')[1]) > args.slots);
        if (removed.some(name => qa.stationBatch.slots[name].status !== 'waiting')) throw Error('末尾烧录位尚未空闲');
        for (const name of removed) delete qa.stationBatch.slots[name];
        qa.batchCapacity = args.slots;
        sessionStorage.qaBatchCapacity = String(qa.batchCapacity);
        return;
      }
      case 'station_batch_stop':
        qa.stationBatch.accepting = false;
        return;
      case 'station_activity':
        if (qa.activityReadError) throw Error('任务同步失败');
        return { endpoint: qa.stationEndpoint, authorizedPorts: qa.grants ?? 0,
          lastClient: qa.client ?? null, lastRejection: qa.rejection ?? null, jobs: qa.agentJobs };
      case 'station_mcp':
        if (args.enable && args.port) {
          if (qa.mcpStartupPort === null) {
            qa.mcpManualPort = args.port;
            sessionStorage.qaMcpManualPort = JSON.stringify(args.port);
          } else {
            qa.mcpStartupPort = args.port;
            sessionStorage.qaMcpStartupPort = JSON.stringify(args.port);
          }
        }
        qa.stationEndpoint = args.enable ? 'http://127.0.0.1:' + args.port + '/mcp' : null;
        qa.stationToken = args.enable ? qa.mockToken() : null;
        qa.stationLanEndpoint = qa.stationLanEnabled && args.enable
          ? 'http://192.168.50.10:' + args.port + '/mcp' : null;
        return;
      case 'station_mcp_reset_token':
        if (qa.tokenResetError) throw Error(qa.tokenResetError);
        sessionStorage.qaMcpGeneration = String(Number(sessionStorage.qaMcpGeneration ?? 0) + 1);
        if (qa.stationEndpoint) qa.stationToken = qa.mockToken();
        return;
      case 'station_mcp_startup':
        qa.mcpManualPort = args.resetPort || args.port !== null ? null : qa.mcpStartupPort ?? qa.mcpManualPort;
        sessionStorage.qaMcpManualPort = JSON.stringify(qa.mcpManualPort);
        qa.mcpStartupPort = args.port;
        sessionStorage.qaMcpStartupPort = JSON.stringify(args.port);
        return;
      case 'station_mcp_lan':
        if (qa.lanPreferenceGate) await qa.lanPreferenceGate;
        if (qa.lanPreferenceError) throw Error(qa.lanPreferenceError);
        qa.stationLanEnabled = args.enabled;
        sessionStorage.qaMcpLanEnabled = String(args.enabled);
        qa.stationLanEndpoint = args.enabled && qa.stationEndpoint
          ? qa.stationEndpoint.replace('127.0.0.1', '192.168.50.10') : null;
        return;
      case 'station_jobs': {
        if (qa.stationHistoryError) throw Error('测试记录读取失败');
        const filter = args.filter;
        const keyword = filter.query?.trim().toLowerCase();
        const rows = (qa.stationJobs ?? qa.agentJobs).filter(job =>
          ['port', 'product', 'batch', 'status', 'id', 'actor'].every(key => !filter[key] || job[key] === filter[key]) &&
          (!keyword || [job.port, job.product, job.batch, job.id, job.image].some(value => value?.toLowerCase().includes(keyword)))
        );
        return rows.slice(filter.offset ?? 0, (filter.offset ?? 0) + (filter.limit ?? 100));
      }
      case 'imager_driver_info':
        return { platform: navigator.userAgent.includes('Windows') ? 'windows' : 'macos', ids: ['1f3a:efe8'] };
      case 'imager_install_driver':
        if (args.vendor !== 'allwinner') throw Error('Unexpected driver vendor');
        return '已确认全志 FEL 设备正在使用 usbUDisc 驱动。';
      case 'imager_usb_targets':
        return qa.attached || [];
      case 'imager_a1_mcp_task':
        return qa.partitionTask ?? null;
      case 'imager_a1_mcp_decide':
        qa.partitionApproval = args;
        qa.partitionTask = null;
        return;
      case 'imager_a1_mcp_cancel':
        qa.partitionRejection = args.id;
        qa.partitionTask = null;
        return;
      case 'imager_a1_inspect':
        return {
          read_only: !!qa.a1ReadOnly, transport: qa.a1ReadOnly ? 'windows-rockusb' : 'libusb', export_allowed: true,
          token: 'qa-a1-inspect', identity: 'disk-fingerprint', directory: 'C:/qa/a1-partition-backups', records: [],
          table: {
            scheme: 'MBR', sectors: 122142720, sector_bytes: 512, mbr_sha256: '0'.repeat(64), compatible: true,
            partitions: [
              {index:1, start:65536, end:196608, name:'kernel', fs:'ext4'},
              {index:2, start:262144, end:4456448, name:'', fs:'SquashFS'},
              {index:3, start:4456448, end:122142720, name:'A1DATA', fs:'ext4'},
            ],
          },
        };
      case 'imager_a1_export':
        if (args.partition !== 3 || args.token !== 'qa-a1-inspect') throw Error('unexpected partition');
        return {path:'C:/qa/p3.bin',partition:3,bytes:117686272*512,sha256:'a'.repeat(64)};
      case 'imager_a1_prepare': {
        if (args.token !== 'qa-a1-inspect') throw Error('invalid A1 session');
        qa.a1Request = args.request;
        const record = {path:'C:/qa/a1-partition-backups/1234', backup:{hashes:{p1:'1'.repeat(64),p2:'2'.repeat(64)}},
          journal:{status:'BACKED_UP',verified:{}}};
        return {token:'qa-a1-preview',digest:'qa-digest',plan:{record,selection:args.request.selection,expected:{},restore:false}};
      }
      case 'imager_a1_cancel':
        return;
      case 'imager_a1_execute':
        throw Error('Offline UI tests must not execute a flash');
      case 'imager_board_loader':
        return 'C:/qa/builtin/MiniLoaderAll.bin';
      case 'imager_emmc_prepare':
        return { token: 'qa-ticket', bytes: 8589934592 };
      case 'imager_emmc_cancel':
        return;
      case 'imager_emmc_erase':
        if (args.token !== 'qa-ticket') throw Error('失效');
        if (qa.failErase) throw Error('连接中断');
        if (qa.holdErase)
          await new Promise((resolve) => {
            qa.finishErase = resolve;
          });
        return 8589934592;
      case 'imager_card_image':
        return { path: args.path, bytes: 1048576, sha256: 'a'.repeat(64) };
      case 'imager_card_list':
        if (qa.readerScanError) throw Error('存储服务不可用');
        if (qa.readerDisconnected) return [];
        return [
          {
            key: '8',
            location: 'qa-usb-reader',
            name: qa.readerName || 'QA Reader',
            identity: 'fixture',
            sector: 512,
            bytes: 8589934592,
          },
        ];
      case 'imager_card_write':
        if (args.card.identity !== 'fixture' || args.image.bytes !== 1048576)
          throw Error('wrong target');
        if (qa.holdCardWrite)
          await new Promise((resolve) => {
            qa.finishCardWrite = resolve;
          });
        if (qa.failCardWrite) throw Error('读卡器连接中断，回读校验未完成');
        if (args.card.location) {
          recordSinglePort('location:' + args.card.location, 'USB 端口 ' + args.card.location, {
            name: args.model + ' · TF / SD', model: args.model, medium: 'TF / SD', kind: 'card',
            image: args.image.path, deviceId: null, options: {},
          });
        }
        return;
      case 'plugin:app|version':
        return '0.1.0-rc.17';
      case 'get_system_proxy':
        return null;
      case 'plugin:updater|check':
        if (qa.updateError) throw Error('QA update offline');
        return qa.update || null;
      case 'plugin:fs|exists':
        if (args.path === 'first-use.pending') return localStorage.qaFirstUsePending === '1';
        return !args.path.endsWith('settings.json') || localStorage.qaSettings != null;
      case 'plugin:fs|remove':
        if (args.path === 'first-use.pending') delete localStorage.qaFirstUsePending;
        return;
      case 'plugin:fs|write_text_file':
        if (qa.exportPending) {
          qa.exported = JSON.parse(new TextDecoder().decode(args));
          qa.exportPending = false;
          return;
        }
        if (qa.failSettings) throw Error('test settings write failed');
        if (qa.holdSave)
          await new Promise((resolve) => {
            qa.finishSave = resolve;
          });
        localStorage.qaSettings = new TextDecoder().decode(args);
        return;
      case 'plugin:fs|read_text_file':
        if (localStorage.qaDelaySettings) {
          await new Promise(resolve => setTimeout(resolve, Number(localStorage.qaDelaySettings)));
        }
        return Array.from(new TextEncoder().encode(localStorage.qaSettings));
      case 'serial_list_ports':
        return qa.serialPorts ?? [];
      case 'serial_is_open':
        return qa.openPort === args.port;
      case 'serial_wait_and_open':
        qa.openPort = args.identity.port;
        return { name: qa.openPort };
      case 'serial_close':
        if (qa.openPort === args.port) qa.openPort = null;
        return;
      case 'workbench_list_devices':
        return qa.devices;
      case 'imager_resolve_flash_target':
        return { ...args, id: 17, boardUid: 'imager-usb:' + args.usbBinding };
      case 'workbench_list_projects':
        return qa.projects || [];
      case 'gateway_channel_status':
        return qa.channel;
      case 'gateway_list_interactions':
        return [];
      case 'workbench_list_tunnel_statuses':
        return qa.tunnels || [];
      case 'plugin:dialog|open':
        qa.lastDialog = args.options;
        return qa.nextFile;
      case 'plugin:dialog|message':
        return qa.confirmPower ? 'Ok' : 'Cancel';
      case 'plugin:dialog|save':
        qa.exportPending = true;
        return 'C:/qa/exported-record.json';
      case 'workbench_scan_flasher_devices':
        if (qa.usbScanError) {
          qa.usbScanErrors = (qa.usbScanErrors ?? 0) + 1;
          throw qa.usbScanError;
        }
        return qa.usb.filter((d) => d.flasherKind === args.kind);
      case 'imager_file_identity':
        if (args.path === qa.slowImage?.path) {
          qa.slowImage.reads++;
          await qa.slowImage.pending;
        }
        if (args.path === qa.unreadableFile) throw Error('测试文件不可读取');
        if (args.path.endsWith('/zephyr.bin'))
          return { sizeBytes: 5946116, sha256: '3c'.repeat(32) };
        return {
          sizeBytes: args.path.endsWith('/system.img') ? 614400 : 1024,
          sha256: (args.path.endsWith('/loader.img') ? '2b' : '1a').repeat(32),
        };
      case 'imager_inspect_image': {
        const applicationOnly = args.path.endsWith('/zephyr.bin');
        const loader = args.path.endsWith('/loader.img');
        return {
          knownF101Loader: false,
          sizeBytes: applicationOnly ? 5946116 : loader ? 1024 : 614400,
          sha256: (applicationOnly ? '3c' : loader ? '2b' : '1a').repeat(32),
          headerHex: '00 00',
          appHex: '01',
          egonAtZero: !loader && !applicationOnly,
          splAt8192: false,
          containerVersion: loader ? 768 : null,
          entries: loader
            ? [
                {
                  name: 'fes1.fex',
                  mainType: 'FES',
                  subtype: 'FES_1-0000000000',
                  sizeBytes: 16,
                  offset: 512,
                },
                {
                  name: 'u-boot.fex',
                  mainType: '12345678',
                  subtype: 'UBOOT_0000000000',
                  sizeBytes: 16,
                  offset: 768,
                },
              ]
            : [],
        };
      }
      case 'imager_prepare_f101_xip':
        if (
          args.applicationPath !== 'C:/qa/zephyr.bin' ||
          args.applicationSha256 !== '3c'.repeat(32) ||
          args.bootSourcePath !== 'C:/qa/xip-boot_spi.bin'
        )
          throw Error('未找到此 F101 XIP 配置的启动段。');
        return 'C:/qa/system.img';
      case 'imager_read_image_reference':
        return {
          documentSha256: 'ab'.repeat(32),
          sha256: '1a'.repeat(32),
          sizeBytes: 614400,
          applicationOffset: 524288,
          applicationBytes: 256,
          boardModel: null,
          fileName: 'system.img',
        };
      case 'imager_firmware_catalog':
        return [];
      case 'imager_inspect_vendor_image':
        return {
          route: args.route,
          path: args.path,
          bytes: 1024,
          format: 'RKFW',
          items: [],
          alternates: qa.fileAlternates || [],
          dependencies: [],
          blockers: [],
        };
      case 'workbench_start_flash': {
        qa.singleFlash = args.singlePort ? args : null;
        qa.tasks = [
          {
            taskId: 'qa-flash',
            deviceId: args.deviceId,
            kind: 'flash',
            status: 'running',
            phase: 'preparing',
            startedAt: 100,
            details: {},
            progressPct: 0,
          },
        ];
        return 'qa-flash';
      }
      case 'workbench_list_tasks':
        if (qa.failRecords) throw Error('test history unavailable');
        return qa.tasks;
      case 'workbench_list_workflow_steps':
        return [{ id: 1, startedAt: 100, stepName: args.taskId, status: 'completed' }];
      case 'supervisor_list_providers':
        return qa.providers;
      case 'supervisor_list_policies':
        return qa.policies;
      case 'supervisor_save_provider': {
        const item = { ...args.request, id: args.request.id ?? 1 };
        qa.providers = [item];
        return item;
      }
      case 'supervisor_test_provider':
        return { ok: true, latencyMs: 12 };
      case 'supervisor_save_policy': {
        const item = { ...args.policy, id: args.policy.id ?? 1 };
        qa.policies = [item];
        return item;
      }
      case 'diagnostics_get_status':
        if (qa.failDiagnostics) throw Error('test diagnostics unavailable');
        return { enabled: false, state: 'disabled', pendingCount: 0 };
      case 'diagnostics_set_enabled':
        return { enabled: args.enabled, state: args.enabled ? 'enabled' : 'disabled', pendingCount: 0 };
      case 'cloud_sync_set_enabled':
        return { enabled: args.enabled, state: args.enabled ? 'enabled' : 'disabled' };
      case 'cloud_sync_get_status':
        return { enabled: false, state: 'disabled' };
      case 'plugin:opener|open_url':
        qa.url = args.url;
        return;
      case 'auth_get_user':
        return null;
      case 'plugin:fs|mkdir':
      case 'hotplug_start':
      case 'plugin:window|show':
        return;
      case 'efex_set_usb_backend':
        (qa.backendChanges ??= []).push(args.backend);
        return;
      case 'supervisor_list_runs':
        return qa.runs || [];
      case 'supervisor_list_rounds':
        return qa.rounds || [];
      case 'supervisor_control_run':
        qa.runs = [];
        return;
      case 'supervisor_list_human_requests':
      case 'diagnostics_list_incidents':
      case 'workbench_list_hosts':
      case 'adb_list_devices':
        return [];
      case 'ch347_list_devices':
        return qa.powerDevices ?? [];
      default:
        throw Error('Unconfigured test IPC: ' + cmd);
    }
  },
  { shouldMockEvents: true }
);
