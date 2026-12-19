"""Supplementary UI regression with isolated in-memory IPC. Requires Playwright and a built frontend."""
import argparse
from datetime import datetime, timezone
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import json
import re
from pathlib import Path
from threading import Thread

from playwright.sync_api import expect, sync_playwright
from native_smoke import offline_board_fields


def test_first_launch(page, results):
    title = page.get_by_role('heading', name='LYNX Imager', exact=True)
    start = page.get_by_role('button', name='开始使用', exact=True)
    home = page.get_by_role('heading', name='烧录工作台', exact=True)
    expect(title).to_be_visible()
    canvas = page.locator('.first-launch-ascii').bounding_box()
    welcome = page.locator('.first-launch').bounding_box()
    assert canvas == welcome
    expect(home).to_have_count(0)
    page.reload()
    expect(title).to_be_visible()
    start.press('Enter')
    expect(home).to_be_visible()
    page.wait_for_function("JSON.parse(localStorage.qaSettings).firstLaunchComplete === true")
    page.reload()
    expect(home).to_be_visible()
    expect(title).to_have_count(0)
    page.evaluate("""() => {
        localStorage.qaFirstUsePending = '1';
        localStorage.qaDelaySettings = '2000';
        const settings = JSON.parse(localStorage.qaSettings);
        delete settings.firstLaunchComplete;
        localStorage.qaSettings = JSON.stringify({...settings, lastImagePath:'kept.img'});
    }""")
    page.reload()
    expect(title).to_be_visible()
    expect(home).to_have_count(0)
    page.evaluate('delete localStorage.qaDelaySettings')
    page.reload()
    expect(start).to_be_visible()
    start.click()
    expect(home).to_be_visible()
    assert page.evaluate("!localStorage.qaFirstUsePending && JSON.parse(localStorage.qaSettings).lastImagePath === 'kept.img'")
    page.reload()
    expect(home).to_be_visible()
    expect(title).to_have_count(0)
    results.append('首次启动欢迎页：关闭或刷新前保留引导，开始使用后下次直接进入工作台')
    results.append('重装后保留旧设置也显示欢迎页，慢读取不跳过，确认后再次启动直接进入工作台')


def test_settings_help(page, results):
    expect(page.locator('.studio-header summary')).to_have_count(0)
    page.get_by_role('button', name='设置', exact=True).click()
    settings = page.get_by_test_id('settings-panel')
    expect(settings.locator('.studio-header summary')).to_have_count(0)
    settings.get_by_role('button', name='使用帮助', exact=True).press('Enter')
    page.wait_for_function("pageFixture.url === 'https://github.com/dshanpi/lynx-imager'")
    expect(settings).to_be_visible()
    settings.get_by_test_id('settings-close').click()
    expect(page.get_by_role('navigation', name='工作台导航')).to_be_visible()
    results.append('顶部导航菜单已移除，可从设置打开使用帮助并返回原工作区')


def test_settings_maintenance(page, results):
    recent = 'lynx-imager.basic.local-files.v2'
    platforms = 'lynx-imager.saved-platforms.v1'
    page.evaluate("""([recent, platforms]) => {
        localStorage[recent] = '[]';
        localStorage[platforms] = JSON.stringify({items:[{model:'RK3576',medium:'eMMC',boardVariant:''}],capacity:10});
        localStorage['imager.sd-image.test'] = 'firmware.img';
        localStorage['lynx.imager.bootEvidence.test'] = '{}';
        localStorage['lynx-imager.skip-write-reminder.v1'] = '1';
        const settings = JSON.parse(localStorage.qaSettings);
        localStorage.qaSettings = JSON.stringify({...settings, themeMode:'dark', lastImagePath:'firmware.img'});
    }""", [recent, platforms])
    page.reload()
    page.get_by_role('button', name='设置', exact=True).click()
    page.get_by_test_id('settings-category-maintenance').click()
    interval = page.get_by_role('textbox', name='定期清理烧录记录')
    save_interval = page.locator('.cleanup-schedule').get_by_role('button', name='保存', exact=True)
    expect(interval).to_be_enabled()
    expect(interval).to_have_value('')
    for invalid in ['0', '-1', '2.5']:
        interval.fill(invalid)
        expect(save_interval).to_be_disabled()
    interval.fill('13')
    save_interval.click()
    expect(save_interval).to_be_disabled()
    page.get_by_test_id('settings-close').click()
    page.evaluate("""recent => {
        localStorage[recent] = JSON.stringify([{boardId:'rk', boardName:'RK3576', path:'board.img', loaderPath:'loader.bin', sizeBytes:512}]);
        localStorage['lynx-imager.single-targets.v1'] = JSON.stringify([{name:'old',kind:'card',binding:'usb',finishedAt:1}]);
        sessionStorage.qaCleanupSince = Date.now() - 14 * 86400000;
    }""", recent)
    page.reload()
    page.wait_for_function("pageFixture.historyClearedAt && JSON.parse(localStorage['lynx-imager.single-targets.v1']).length===0")
    assert page.evaluate("""([recent,platforms]) => {
        const image = JSON.parse(localStorage[recent])[0];
        return image.path==='board.img' && image.loaderPath==='loader.bin'
          && localStorage['imager.sd-image.test']==='firmware.img'
          && JSON.parse(localStorage.qaSettings).lastImagePath==='firmware.img'
          && JSON.parse(localStorage[platforms]).items[0].model==='RK3576'
          && !localStorage['lynx.imager.bootEvidence.test'];
    }""", [recent, platforms])
    page.get_by_role('button', name='设置', exact=True).click()
    page.get_by_test_id('settings-category-maintenance').click()
    expect(interval).to_have_value('13')
    interval.fill('')
    save_interval.click()
    page.wait_for_function("pageFixture.cleanupDays===null")
    interval.fill('42')
    save_interval.click()
    page.wait_for_function("pageFixture.cleanupDays===42")
    page.evaluate("""() => {
        pageFixture.stationPorts = {usb:{enabled:true, agentFlash:true, routes:{}}};
        pageFixture.stationRecipes = {board:{name:'board'}};
        pageFixture.tasks = [{taskId:'example',status:'success'}];
        pageFixture.mcpStartupPort = 8888;
        pageFixture.powerControlEnabled = true;
        pageFixture.stationLanEnabled = true;
    }""")
    dialog = page.locator('.settings-maintenance-dialog[open]')
    def open_action(action):
        page.get_by_test_id('settings-maintenance-' + action).click()
        expect(dialog.get_by_role('button', name='取消')).to_be_focused()
    def confirm(action):
        open_action(action)
        dialog.get_by_role('button', name='确认恢复' if action == 'defaults' else '确认清空').click()
        expect(page.get_by_test_id('settings-save-success')).to_be_visible()

    open_action('all')
    page.keyboard.press('Escape')
    expect(dialog).to_have_count(0)
    assert page.evaluate("!pageFixture.calls.includes('station_clear_user_data')")
    confirm('defaults')
    expect(interval).to_have_value('')
    assert page.evaluate('pageFixture.cleanupDays===null')
    results.append('定期清理默认关闭，可设置天数，重启后补做，保留平台及镜像、Loader 和写卡路径')
    assert page.evaluate("""() => JSON.parse(localStorage.qaSettings).themeMode==='light'
        && JSON.parse(localStorage.qaSettings).firstLaunchComplete
        && JSON.parse(localStorage.qaSettings).lastImagePath==='firmware.img'
        && pageFixture.mcpStartupPort===null && pageFixture.mcpManualPort===null
        && !pageFixture.stationLanEnabled && !pageFixture.powerControlEnabled
        && !!pageFixture.stationPorts.usb && pageFixture.tasks.length===1
        && !localStorage['lynx-imager.skip-write-reminder.v1']""")
    page.evaluate("pageFixture.stationBusy=['usb']")
    open_action('history')
    dialog.get_by_role('button', name='确认清空').click()
    expect(page.get_by_test_id('settings-save-error')).to_contain_text('任务结束')
    assert page.evaluate("key => localStorage[key] !== undefined", recent)
    page.evaluate("pageFixture.stationBusy=[]")
    page.evaluate("""() => {
        const settings = JSON.parse(localStorage.qaSettings);
        localStorage.qaSettings = JSON.stringify({...settings, aiSshUser:'keep-this-preference'});
        pageFixture.failSettings=true;
    }""")
    open_action('history')
    dialog.get_by_role('button', name='确认清空').click()
    expect(page.get_by_test_id('settings-save-error')).to_contain_text('test settings write failed')
    page.evaluate('pageFixture.failSettings=false')
    confirm('history')
    assert page.evaluate("""([recent,platforms]) => !localStorage[recent]
        && !localStorage['imager.sd-image.test'] && !localStorage['lynx.imager.bootEvidence.test']
        && JSON.parse(localStorage[platforms]).items.length===1 && !!pageFixture.stationPorts.usb
        && JSON.parse(localStorage.qaSettings).lastImagePath===null
        && JSON.parse(localStorage.qaSettings).aiSshUser==='keep-this-preference'""", [recent, platforms])
    page.evaluate("pageFixture.tasks=[{taskId:'another',status:'success'}]")
    confirm('ports')
    assert page.evaluate("!pageFixture.stationPorts.usb && !!pageFixture.stationRecipes.board && pageFixture.tasks.length===1")
    confirm('all')
    assert page.evaluate("!pageFixture.stationRecipes.board && !pageFixture.tasks.length")
    page.get_by_test_id('settings-close').click()
    page.reload()
    expect(page.get_by_role('heading', name='烧录工作台')).to_be_visible()
    assert page.evaluate("key => !JSON.parse(localStorage[key]).items.length", platforms)
    results.append('数据管理：恢复默认、取消、任务忙时拒绝、分项清理与全部清空持久化')


def test_online_ports(page, results):
    panel = page.get_by_role('region', name='在线烧录端口')
    expect(panel).to_have_text('暂无在线烧录端口')
    board = {'physical': 'location:pciroot(0)#usbroot(0)#usb(9)#usb(2)',
             'location': '9.2', 'vendor': 'rockchip', 'name': '二号工位', 'model': 'RK3576'}
    fresh = {'physical': '2:9.4', 'location': '2:9.4', 'vendor': 'allwinner', 'name': None, 'model': None}
    def plug(rows):
        page.evaluate("""rows => {
          pageFixture.onlinePorts = rows;
          return window.__TAURI_INTERNALS__.invoke('plugin:event|emit', {event:'usb-hotplug', payload:{}});
        }""", rows)
    plug([board, fresh])
    expect(panel.get_by_role('listitem')).to_have_count(2)
    expect(panel).to_contain_text('二号工位 · USB 端口 9.2')
    expect(panel).to_contain_text('配置 · RK3576')
    expect(panel).to_contain_text('全志烧录设备')
    navigation = page.get_by_role('navigation', name='工作台导航')
    navigation.get_by_role('button', name='端口管理').click()
    plug([fresh])
    expect(panel.get_by_role('listitem')).to_have_count(1)
    expect(panel).not_to_contain_text('RK3576')
    page.evaluate('pageFixture.onlineReadError = true')
    plug([])
    expect(panel).to_have_text('暂时无法检测烧录端口')
    page.evaluate('pageFixture.onlineReadError = false')
    plug([])
    expect(panel).to_have_text('暂无在线烧录端口')
    navigation.get_by_role('button', name='工作台概览').click()
    assert 'workbench_start_flash' not in page.evaluate('pageFixture.calls')
    results.append('全局侧栏实时显示已绑定和新接入的在线设备，拔出、检测失败和恢复均更新')


def test_shared_flash_port(page, results):
    page.evaluate("""() => {
      const qa = pageFixture;
      qa.previousPorts = qa.stationPorts;
      qa.previousRecipes = qa.stationRecipes;
      qa.stationRecipes = Object.fromEntries(['F101', 'RK3576'].map(model =>
        [model, {name:model, model, kind:model==='F101'?'openixcli':'openrockcli', medium:'eMMC', image:model+'.img', options:{}}]));
      qa.stationRecipes['RK3576 恢复镜像'] = {...qa.stationRecipes.RK3576, name:'RK3576 恢复镜像', image:'rescue.img'};
      qa.deviceChoices.RK3576 = ['9.1','9.2'].map(key => ({label:'RK3576 · Maskrom',location:'USB '+key,modelVerified:true,
        target:{key,physical:'socket-'+key,vid:0x2207,pid:0x350e,mode:'maskrom',chip:'RK3576'}}));
      qa.stationPorts = {'USB 端口 9.1': {physical:'socket-9.1', routes:{F101:'f101-key'},
        observedRoutes:{RK3576:'rk-key'}, selected:'F101', enabled:true, agentFlash:true, agentBind:false}};
    }""")
    nav = page.get_by_role('navigation', name='工作台导航')
    nav.get_by_role('button', name='端口管理').click()
    devices = page.get_by_role('region', name='烧录设备', exact=True)
    expect(devices).to_have_count(0)
    ports = page.get_by_role('region', name=re.compile(r'^烧录端口'))
    expect(ports).to_contain_text('烧录端口 9.1')
    expect(ports).to_contain_text('待绑定：RK3576')
    ports.get_by_role('button', name='管理 烧录端口 9.1').click()
    serial_grant = page.get_by_role('checkbox', name=re.compile('允许 Agent 修改串口'))
    expect(serial_grant).not_to_be_checked()
    serial_grant.check()
    page.get_by_role('combobox', name='当前烧录配置', exact=True).select_option('RK3576')
    expect(page.get_by_role('combobox', name='检测到的烧录端口')).to_have_value('rk-key')
    page.get_by_role('checkbox', name='RK3576 恢复镜像', exact=True).check()
    page.get_by_role('button', name='保存更改').click()
    expect(ports).to_contain_text('已绑定 3 份')
    expect(ports).to_contain_text('允许修改串口')
    current = ports.get_by_role('combobox', name='烧录端口 9.1 的当前烧录配置')
    expect(current).to_have_value('RK3576')
    current.select_option('RK3576 恢复镜像')
    page.wait_for_function("pageFixture.stationPorts['USB 端口 9.1'].selected === 'RK3576 恢复镜像'")
    nav.get_by_role('button', name='工作台概览').click()
    nav.get_by_role('button', name='端口管理').click()
    expect(current).to_have_value('RK3576 恢复镜像')
    assert page.evaluate("""() => {
      const port = pageFixture.stationPorts['USB 端口 9.1'];
      return port.routes.F101 === 'f101-key' && port.routes.RK3576 === 'rk-key'
        && port.routes['RK3576 恢复镜像'] === 'rk-key' && !port.agentBind
        && port.agentSerial && port.agentFlash
        && !pageFixture.deviceSubmission && !pageFixture.powerCommands;
    }""")
    ports.get_by_role('button', name='管理 烧录端口 9.1').click()
    expect(serial_grant).to_be_checked()
    serial_grant.uncheck()
    page.get_by_role('button', name='保存更改').click()
    expect(ports).not_to_contain_text('允许修改串口')
    page.wait_for_function("pageFixture.stationPorts['USB 端口 9.1'].agentSerial === false")
    assert page.evaluate("pageFixture.stationPorts['USB 端口 9.1'].agentFlash === true")
    results.append('Agent 修改串口默认关闭，授权、回显和撤销均保留烧录权限')
    nav.get_by_role('button', name='工作台概览').click()
    page.get_by_role('button', name='选择烧录设备', exact=True).click()
    expect(devices).to_contain_text('2 个型号')
    devices.locator('.device-profile-row').filter(has_text='RK3576').get_by_role('button', name='选择在线设备').click()
    picker = devices.get_by_role('combobox', name='在线设备')
    expect(picker.locator('option')).to_have_count(3)
    expect(picker).to_have_value('')
    expect(devices.get_by_role('button', name='核对并烧录')).to_have_count(0)
    devices.get_by_role('checkbox', name='允许 MCP 使用此配置烧录同型号设备').check()
    picker.select_option(label='RK3576 · Maskrom · USB 9.2')
    devices.get_by_role('button', name='核对并烧录').click()
    expect(devices.get_by_role('heading', name='确认写入 RK3576 · USB 9.2？')).to_be_visible()
    devices.get_by_role('button', name='确认写入', exact=True).click()
    page.wait_for_function("pageFixture.deviceSubmission?.target.key === '9.2'")
    assert page.evaluate("pageFixture.deviceSubmission.recipe.name === 'RK3576' && pageFixture.stationPorts['USB 端口 9.1'].selected === 'RK3576 恢复镜像'")
    nav.get_by_role('button', name='工作台概览').click()
    page.evaluate("pageFixture.stationPorts = pageFixture.previousPorts; pageFixture.stationRecipes = pageFixture.previousRecipes; pageFixture.deviceFlashGrants = []")
    results.append('端口管理仅展示烧录端口，同一端口保存并切换三份配置，按型号烧录可另选在线设备')


def test_serial_binding(page, results):
    page.evaluate("""() => {
      pageFixture.previousPorts = pageFixture.stationPorts;
      const port = {routes:{}, physical:'usb-a', enabled:true, selected:'RK3576'};
      pageFixture.stationPorts = {A:port, B:{...port, physical:'usb-b'}};
      pageFixture.serialPorts = [];
    }""")
    navigation = page.get_by_role('navigation', name='工作台导航')
    navigation.get_by_role('button', name='端口管理').click()
    first = page.get_by_role('button', name='A 的调试串口：未绑定')
    first.click()
    editor = page.get_by_role('group', name='A 的串口绑定')
    expect(editor.get_by_role('combobox')).to_be_disabled()
    page.evaluate("""pageFixture.serialPorts = [{name:'COM7',vid:1,pid:2,serialNumber:'board',
      interfaceNumber:0,description:'USB UART',manufacturer:''}]""")
    editor.get_by_role('button', name='刷新').click()
    editor.get_by_role('combobox').select_option('COM7')
    editor.get_by_role('button', name='保存').click()
    paired = page.get_by_role('button', name='A 的调试串口：COM7')
    expect(paired).to_be_visible()
    page.get_by_role('button', name='B 的调试串口：未绑定').click()
    other = page.get_by_role('group', name='B 的串口绑定')
    expect(other.locator('option[value=COM7]')).to_be_disabled()
    other.get_by_role('button', name='取消').click()
    page.evaluate('pageFixture.serialPorts = []')
    paired.click()
    editor.get_by_role('button', name='解除串口绑定').click()
    expect(first).to_be_visible()
    assert page.evaluate("pageFixture.stationPorts.A.selected === 'RK3576'")
    navigation.get_by_role('button', name='工作台概览').click()
    page.evaluate("pageFixture.stationPorts = pageFixture.previousPorts")
    results.append('调试串口绑定、刷新、重复分配拦截与离线解绑')


def test_multiple_debug_boards(page, results):
    page.evaluate("""() => {
      pageFixture.previousPorts = pageFixture.stationPorts;
      pageFixture.stationPorts = {A:{physical:'usb-a', selected:'RK', routes:{RK:'usb-a',Linux:'usb-a'}, enabled:true}};
      pageFixture.serialPorts = ['COM7','COM8'].map(name => ({name,vid:1,pid:2,serialNumber:name,
        interfaceNumber:0,description:'USB UART',manufacturer:''}));
      pageFixture.powerDevices = [{index:1, controllerId:'hub'}];
      pageFixture.powerControlEnabled = true; pageFixture.powerCommands = [];
    }""")
    nav = page.get_by_role('navigation', name='工作台导航')
    nav.get_by_role('button', name='端口管理').click()
    add_board = page.get_by_role('button', name='添加板子', exact=True)
    expect(add_board).to_have_text('')
    expect(add_board).to_have_attribute('title', '添加板子')
    expect(page.locator('.port-board-heading')).to_have_count(0)
    initial_row = page.locator('.ports-row').bounding_box()
    add_board.click()
    popup = page.get_by_role('dialog', name='添加板子')
    field = popup.get_by_role('textbox', name='板子名称')
    expect(field).to_be_focused()
    assert page.locator('.ports-row').bounding_box() == initial_row
    field.press('Escape')
    expect(popup).not_to_be_visible()
    expect(add_board).to_be_focused()
    add_board.press('Enter')
    field.fill('临时名称')
    popup.get_by_role('button', name='取消').click()
    expect(add_board).to_be_focused()
    add_board.click()
    expect(field).to_have_value('')
    field.fill('板 B')
    field.press('Enter')
    expect(popup).not_to_be_visible()
    expect(add_board).to_be_focused()
    expect(page.locator('.port-board-heading strong')).to_have_text(['默认', '板 B'])
    for board, com, gpio in [('默认','COM7','GPIO4'), ('板 B','COM8','GPIO5')]:
        row = page.get_by_role('group', name=board, exact=True)
        row.get_by_role('button', name=re.compile('的电源')).click()
        form = page.get_by_role('group', name='A 的电源绑定')
        expect(page.get_by_role('dialog', name='电源绑定')).to_have_accessible_description('A / RK / ' + board)
        form.get_by_role('button', name='检测控制器').click()
        expect(form.get_by_label('电源控制器')).to_have_value('hub')
        if gpio == 'GPIO5':
            expect(form.get_by_role('radio', name='GPIO4')).to_be_disabled()
        else:
            form.get_by_role('switch', name='允许 Agent 控制此板电源').uncheck()
        form.get_by_role('radio', name=gpio).check()
        form.get_by_role('button', name='保存绑定').click()
        status = '允许控制电源' if gpio == 'GPIO5' else board + ' · 仅手动控电'
        badge = page.locator('.port-permissions').get_by_text(status, exact=True)
        expect(badge).to_be_visible()
        if gpio == 'GPIO5':
            expect(badge).to_have_attribute('title', board)
        expect(row).not_to_contain_text(status)
        expect(row.get_by_role('button', name=re.compile('的调试串口：未绑定'))).to_be_visible()
        if gpio == 'GPIO4':
            expect(page.get_by_role('group', name='板 B', exact=True).get_by_role('button', name=re.compile('的电源：未绑定'))).to_be_visible()
        row.get_by_role('button', name=re.compile('的调试串口')).click()
        form = page.get_by_role('group', name='A 的串口绑定')
        expect(page.get_by_role('dialog', name='串口绑定')).to_have_accessible_description('A / RK / ' + board)
        if com == 'COM8':
            expect(form.locator('option[value=COM7]')).to_be_disabled()
        form.get_by_role('combobox').select_option(com)
        form.get_by_role('button', name='保存').click()
    selector = page.get_by_role('combobox', name='A 的当前烧录配置')
    selector.select_option('Linux')
    expect(page.get_by_role('group', name='板 B', exact=True)).to_have_count(0)
    expect(page.get_by_role('button',name='A 的调试串口：未绑定')).to_be_visible()
    selector.select_option('RK')
    page.get_by_role('button', name='A / 板 B 的电源：GPIO5').click()
    page.get_by_role('button', name='上电', exact=True).click()
    expect(page.get_by_role('status').filter(has_text='已发送上电指令')).to_be_visible()
    assert page.evaluate("""() => {
      const boards = pageFixture.stationPorts.A.boards.RK;
      const [command] = pageFixture.powerCommands;
      return boards[0].serial.port === 'COM7' && boards[1].serial.port === 'COM8' &&
        boards[0].power.gpio === 4 && command.expected.gpio === 5 &&
        command.target.board === boards[1].id && command.target.product === 'RK';
    }""")
    page.get_by_role('button', name='解除电源绑定').click()
    expect(page.get_by_role('button', name='A / 板 B 的电源：未绑定')).to_be_visible()
    expect(page.get_by_role('button', name='A / 默认 的电源：GPIO4')).to_be_visible()
    expect(page.get_by_role('button', name='A / 板 B 的调试串口：COM8')).to_be_visible()
    minus = page.get_by_role('button', name='移除 默认', exact=True)
    removal = page.get_by_role('dialog', name='移除「默认」？')
    minus.click()
    expect(removal).to_have_accessible_description('将解除串口 COM7 和电源通道 GPIO4 的绑定。')
    cancel = removal.get_by_role('button', name='取消')
    expect(cancel).to_be_focused()
    cancel.click()
    expect(minus).to_be_focused()
    minus.click()
    page.keyboard.press('Escape')
    expect(removal).not_to_be_visible()
    minus.click()
    removal.get_by_role('button', name='确认移除').click()
    expect(page.locator('.port-board-heading')).to_have_count(0)
    page.get_by_role('button', name='A 的调试串口：COM8').click()
    expect(page.get_by_role('dialog', name='串口绑定')).to_have_accessible_description('A / RK')
    page.keyboard.press('Escape')
    add_board.click()
    field.fill('板 C')
    field.press('Enter')
    expect(page.locator('.port-board-heading strong')).to_have_text(['板 B', '板 C'])
    nav.get_by_role('button', name='工作台概览').click()
    page.evaluate('pageFixture.stationPorts = pageFixture.previousPorts; pageFixture.powerControlEnabled = false')
    results.append('同配置双板串口与独立电源绑定、跨配置切换和指定板控电')


def test_port_power(page, results):
    page.evaluate("""() => {
      pageFixture.previousPorts = pageFixture.stationPorts;
      const port = {routes:{}, enabled:true, selected:'RK3576',agentFlash:true};
      pageFixture.stationPorts = {A:{...port,physical:'usb-a'}, B:{...port,physical:'usb-b'}};
      pageFixture.powerDevices = [{index:1, name:'CH347F: CH347F.M0:USB2.0 To SPI&I2C&JTAG&SWD', controllerId:'power-A'}];
      pageFixture.powerCommands = [];
      pageFixture.powerScans = 0;
      pageFixture.powerCallBaseline = pageFixture.calls.length;
    }""")
    nav = page.get_by_role('navigation', name='工作台导航')
    nav.get_by_role('button', name='端口管理').click()
    bind = page.get_by_role('button', name='A 的电源：未绑定')
    toggle = page.get_by_role('switch', name='电源控制', exact=True)
    expect(toggle).not_to_be_checked()
    expect(bind).to_be_disabled()
    unrelated = page.get_by_role('button', name='管理 B', exact=True)
    page.evaluate('pageFixture.powerPreferenceGate = new Promise(r => { pageFixture.finishPreference = r }); void 0')
    toggle.click()
    expect(toggle).to_be_checked()
    expect(unrelated).to_be_enabled()
    expect(bind).to_be_disabled()
    page.evaluate("pageFixture.powerPreferenceError='保存失败'; pageFixture.finishPreference()")
    expect(page.get_by_role('alert')).to_contain_text('保存失败')
    expect(toggle).not_to_be_checked()
    page.evaluate('pageFixture.powerPreferenceError = null; pageFixture.holdNextSnapshot = true')
    page.wait_for_function('!!pageFixture.releaseSnapshot')
    toggle.check()
    bind.click()
    form = page.get_by_role('group', name='A 的电源绑定')
    grant = form.get_by_role('switch', name='允许 Agent 控制此板电源')
    expect(grant).to_be_checked()
    page.evaluate('async () => { pageFixture.releaseSnapshot(); await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))) }')
    expect(toggle).to_be_checked()
    expect(grant).to_be_visible()
    assert page.evaluate("!pageFixture.calls.slice(pageFixture.powerCallBaseline).some(c => ['station_power_controllers','ch347_list_devices','ch347_open'].includes(c))")
    form.get_by_role('button', name='检测控制器').click()
    controller = form.get_by_label('电源控制器')
    expect(controller).to_have_value('power-A')
    expect(controller.locator('option:checked')).to_have_text('DshanPI USBToolBox V1')
    form.get_by_role('radio', name='GPIO5').check()
    expect(grant).to_be_checked()
    form.get_by_role('button', name='保存').click()
    saved = page.get_by_role('button', name='A 的电源：GPIO5')
    expect(saved).to_be_visible()
    assert page.evaluate('pageFixture.powerCommands.length === 0')
    page.get_by_role('button', name='B 的电源：未绑定').click()
    other = page.get_by_role('group', name='B 的电源绑定')
    other_grant = other.get_by_role('switch', name='允许 Agent 控制此板电源')
    other_grant.uncheck()
    page.evaluate("pageFixture.powerDevices.unshift({...pageFixture.powerDevices[0], index:3, controllerId:'power-B'})")
    other.get_by_role('button', name='检测控制器').click()
    expect(other.locator('option[value="power-B"]')).to_have_text('DshanPI USBToolBox V1 · #3')
    other_controller = other.get_by_label('电源控制器')
    expect(other_controller).to_have_value('power-A')
    other_controller.select_option('power-B')
    other.get_by_role('button', name='检测控制器').click()
    expect(other_controller).to_be_enabled()
    expect(other_controller).to_have_value('power-B')
    other_controller.select_option(label='DshanPI USBToolBox V1 · #1')
    expect(other.get_by_role('radio', name='GPIO5')).to_be_disabled()
    other.get_by_role('radio', name='GPIO4').check()
    other.get_by_label('上电电平').select_option('low')
    expect(other_grant).not_to_be_checked()
    other.get_by_role('button', name='保存绑定').click()
    page.get_by_role('button', name='B 的电源：GPIO4').click()
    expect(other_grant).not_to_be_checked()
    other.get_by_role('button', name='关闭').click()
    saved.click()
    expect(grant).to_be_checked()
    toggle.uncheck()
    expect(form).to_have_count(0)
    expect(saved).to_be_disabled()
    assert page.evaluate('pageFixture.stationPorts.A.boards.RK3576[0].power.agentControl && pageFixture.powerScans === 3 && pageFixture.powerCommands.length === 0')
    toggle.check()
    saved.click()
    page.evaluate('pageFixture.powerCommandGate = new Promise(r => { pageFixture.finishCommand = r }); void 0')
    form.get_by_role('button', name='上电', exact=True).click()
    page.wait_for_function('pageFixture.powerCommands.length === 1')
    expect(form.get_by_role('button', name='断电', exact=True)).to_be_disabled()
    expect(unrelated).to_be_enabled()
    page.evaluate('pageFixture.finishCommand()')
    expect(form.get_by_role('status')).to_have_text('已发送上电指令')
    form.get_by_role('button', name='断电', exact=True).click()
    assert page.evaluate('pageFixture.powerCommands.length === 1')
    page.evaluate('pageFixture.confirmPower = true')
    form.get_by_role('button', name='断电', exact=True).click()
    expect(form.get_by_role('status')).to_have_text('已发送断电指令')
    assert page.evaluate("""pageFixture.powerCommands.every(c => c.name === 'A' &&
      c.expected.controllerId === 'power-A' && c.expected.gpio === 5)""")
    form.get_by_role('radio', name='GPIO5').focus()
    page.keyboard.press('ArrowRight')
    expect(form.get_by_role('radio', name='GPIO6')).to_be_checked()
    expect(grant).to_be_checked()
    expect(form.get_by_role('button', name='上电', exact=True)).to_be_disabled()
    form.get_by_role('button', name='关闭').click()
    page.evaluate("pageFixture.powerDevices = pageFixture.powerDevices.filter(d => d.controllerId === 'power-B')")
    saved.click()
    form.get_by_role('button', name='检测控制器').click()
    expect(form.get_by_role('button', name='上电', exact=True)).to_be_disabled()
    expect(controller).to_have_value('power-A')
    expect(form.get_by_label('电源控制器').locator('option:checked')).to_have_text('DshanPI USBToolBox V1（未检测到）')
    page.evaluate('pageFixture.powerDevices = []')
    form.get_by_role('button', name='检测控制器').click()
    expect(controller).to_be_enabled()
    expect(controller.locator('option:checked')).to_have_text('DshanPI USBToolBox V1（未检测到）')
    grant.uncheck()
    form.get_by_role('button', name='保存').click()
    saved.click()
    expect(grant).not_to_be_checked()
    form.get_by_role('button', name='解除电源绑定').click()
    expect(bind).to_be_visible()
    assert page.evaluate("pageFixture.stationPorts.A.agentFlash && pageFixture.powerCommands.length === 2 && pageFixture.powerScans === 5")
    toggle.uncheck()
    nav.get_by_role('button', name='工作台概览').click()
    page.evaluate('pageFixture.stationPorts = pageFixture.previousPorts')
    results.append('电源通道绑定、按端口授权、手动控制、取消断电与离线解绑')


def test_chip_wall(page, results):
    wall = page.locator('.product-wall-canvas')
    chip_list = page.get_by_role('list', name='芯片列表')
    toggle = page.get_by_role('button', name='按型号选择芯片')
    # Sample the centre scanline over several frames to check actual canvas motion.
    frames_differ = """async canvas => {
      const ctx = canvas.getContext('2d');
      const sample = () => ctx.getImageData(0, Math.floor(canvas.height / 2), canvas.width, 1).data;
      const before = sample();
      for (let i = 0; i < 6; i++) await new Promise(requestAnimationFrame);
      return sample().some((value, i) => value !== before[i]);
    }"""
    for preference in ('reduce', 'no-preference'):
        page.emulate_media(reduced_motion=preference)
        expect(wall).to_be_visible()
        wall.scroll_into_view_if_needed()
        toggle.focus()
        expect(chip_list).to_be_hidden()
        assert wall.evaluate(frames_differ), preference
        page.get_by_role('button', name='暂停图块动画').press('Enter')
        assert not wall.evaluate(frames_differ), preference
        page.get_by_role('button', name='播放图块动画').press('Enter')
        assert wall.evaluate(frames_differ), preference
    page.emulate_media(reduced_motion='null')
    toggle.press('Enter')
    chip = chip_list.get_by_role('button', name='RK3576 瑞芯微')
    chip.press('Enter')
    expect(page.get_by_role('heading', name='RK3576 产品')).to_be_focused()
    page.get_by_role('button', name='返回芯片平台').press('Enter')
    expect(chip).to_be_focused()
    page.get_by_role('button', name='返回图块墙').press('Enter')
    expect(wall).to_be_visible()
    results.append('工作台芯片图块墙在两种系统动画设置下均可播放和暂停，可通过键盘选择型号并返回')


def test_mcp_service(page, results):
    activity = page.get_by_role('region', name='MCP 烧录活动')
    navigation = page.get_by_role('navigation', name='工作台导航')
    mcp = navigation.get_by_role('button', name='MCP 接口', exact=True)
    home = navigation.get_by_role('button', name='工作台概览', exact=True)
    home_mcp = page.get_by_role('region', name='烧录工作台').get_by_role('region', name='MCP 烧录接口')
    home_open = home_mcp.get_by_role('button', name='打开 MCP 接口', exact=True)
    page.context.grant_permissions(['clipboard-read', 'clipboard-write'])

    expect(activity).to_have_count(0)
    expect(home_mcp.get_by_role('heading', name='MCP 烧录接口')).to_be_visible()
    expect(home_mcp.get_by_role('button')).to_have_count(1)
    expect(home_mcp.get_by_role('textbox')).to_have_count(0)
    home_open.click()
    expect(activity).to_be_visible()
    port = page.get_by_label('监听端口')
    start = page.get_by_role('button', name='启动 MCP 服务', exact=True)
    stop = page.get_by_role('button', name='停止 MCP 服务', exact=True)
    startup = page.locator('.mcp-service > header').get_by_role('switch', name='随软件启动', exact=True)
    lan = page.get_by_role('switch', name='局域网访问')
    copy_connection = page.get_by_role('button', name='复制地址和令牌')

    def check_copy(address):
        copy_connection.click()
        expect(copy_connection).to_have_attribute('data-copied', 'true')
        copied = page.evaluate("async () => (await navigator.clipboard.readText()).replaceAll('\\r\\n', '\\n')")
        assert copied == f'URL: {address}\nAuthorization: Bearer qa-test-token-18766'

    expect(lan).not_to_be_checked()
    expect(startup).not_to_be_checked()
    expect(copy_connection).to_be_disabled()
    port.fill('0')
    expect(start).to_be_disabled()
    expect(startup).to_be_disabled()
    port.fill('18766')
    page.evaluate("() => { pageFixture.lanPreferenceGate = new Promise(r => { pageFixture.finishLan = r }); }")
    lan.click()
    expect(start).to_be_enabled()
    expect(port).to_be_enabled()
    expect(startup).to_be_enabled()
    expect(lan).to_be_checked()
    expect(lan).to_be_disabled()
    expect(page.locator('#mcp-service-state')).to_have_text('未启动')
    page.evaluate("() => { pageFixture.lanPreferenceError = '无法保存局域网设置'; pageFixture.finishLan(); }")
    expect(page.get_by_role('alert').filter(has_text='无法保存局域网设置')).to_be_visible()
    expect(lan).not_to_be_checked()
    page.evaluate("() => { pageFixture.lanPreferenceError = null; pageFixture.releaseSnapshot = null; pageFixture.holdNextSnapshot = true; }")
    page.wait_for_function("!!pageFixture.releaseSnapshot")
    lan.check()
    expect(lan).to_be_enabled()
    page.evaluate("async () => { pageFixture.releaseSnapshot(); await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))); }")
    expect(lan).to_be_checked()
    expect(start).to_be_enabled()
    assert not page.evaluate("pageFixture.calls.includes('station_mcp')")
    lan.uncheck()
    expect(lan).to_be_enabled()
    startup.check()
    expect(startup).to_be_checked()
    expect(start).to_be_enabled()
    expect(startup.locator('..')).to_have_attribute('title', '启动时监听端口 18766')
    start.click()
    expect(stop).to_be_enabled()
    expect(page.get_by_label('连接地址', exact=True)).to_have_value('http://127.0.0.1:18766/mcp')
    expect(port).to_be_disabled()
    expect(copy_connection).to_be_enabled()
    check_copy('http://127.0.0.1:18766/mcp')
    page.evaluate("""() => {
      pageFixture.partitionTask = {
        job_id:'a1-test', operation:'write', status:'AWAITING_CONFIRMATION', key:'1:9.2',
        expires_at: Math.floor(Date.now()/1000)+300, confirmation_sha256:'one-time',
        target:{port:'烧录端口 9.2',product:'RK3576',physical:'1:9.2'},
        ranges:{write:[{name:'p2'},{name:'p1'}],protect:[{name:'boot'},{name:'gap'},{name:'p3'}]},
        backup_path:'C:/qa/a1',source_sha256:'1'.repeat(64),image:'C:/qa/a1.img.gz'
      };
    }""")
    panel = page.get_by_role('region', name='A1 分区任务')
    confirm = panel.get_by_role('button', name='确认写入')
    expect(panel).to_contain_text('p2 → p1')
    expect(panel).to_contain_text('保留 引导区、间隙、p3')
    expect(confirm).to_be_disabled()
    panel.get_by_role('checkbox').check()
    panel.get_by_role('textbox').fill('A1 1:9.3')
    expect(confirm).to_be_disabled()
    panel.get_by_role('textbox').fill('A1 1:9.2')
    expect(confirm).to_be_enabled()
    page.evaluate("pageFixture.pendingWrite = {...pageFixture.partitionTask}")
    page.evaluate("Object.assign(pageFixture.partitionTask,{job_id:'a1-restore',operation:'restore'})")
    expect(panel.get_by_role('button', name='确认恢复')).to_be_disabled()
    expect(panel.get_by_role('checkbox')).not_to_be_checked()
    panel.get_by_role('button', name='拒绝').click()
    expect(panel).to_have_count(0)
    assert page.evaluate("pageFixture.partitionRejection==='a1-restore' && !pageFixture.partitionApproval")
    page.evaluate("pageFixture.partitionTask = pageFixture.pendingWrite")
    panel.get_by_role('checkbox').check()
    panel.get_by_role('textbox').fill('A1 1:9.2')
    confirm.click()
    expect(panel).to_have_count(0)
    assert page.evaluate("pageFixture.partitionApproval") == {
        'id': 'a1-test', 'digest': 'one-time', 'confirmation': 'A1 1:9.2', 'acknowledged': True}
    results.append('MCP 分区确认绑定端口及单次任务，恢复需重新授权')
    help_panel = page.locator('.mcp-help')
    help_panel.locator('summary').click()
    page.evaluate("() => { pageFixture.lanPreferenceGate = new Promise(r => { pageFixture.finishLan = r }); }")
    lan.click()
    expect(stop).to_be_enabled()
    expect(lan).to_be_checked()
    expect(page.locator('#mcp-service-state')).to_have_text('监听中')
    expect(page.get_by_label('连接地址', exact=True)).to_have_value('http://127.0.0.1:18766/mcp')
    page.evaluate("pageFixture.finishLan()")
    expect(page.get_by_label('局域网连接地址')).to_have_value('http://192.168.50.10:18766/mcp')
    expect(page.get_by_label('本机连接地址')).to_have_value('http://127.0.0.1:18766/mcp')
    expect(help_panel).to_have_attribute('open', '')
    home.click()
    expect(home_mcp.get_by_role('button')).to_have_count(1)
    expect(home_mcp.get_by_role('textbox')).to_have_count(0)
    home_open.click()
    expect(lan).to_be_checked()
    expect(startup).to_be_checked()
    startup.uncheck()
    expect(startup).not_to_be_checked()
    expect(stop).to_be_enabled()
    check_copy('http://192.168.50.10:18766/mcp')
    lan.click()
    expect(page.get_by_label('连接地址', exact=True)).to_have_value('http://127.0.0.1:18766/mcp')
    page.get_by_role('button', name='显示令牌').click()
    expect(page.get_by_label('Bearer 令牌')).to_have_value('qa-test-token-18766')
    page.get_by_role('button', name='隐藏令牌').click()
    page.evaluate("""() => {
      pageFixture.agentJobs = [{id:'qa-mcp', port:'USB-A', product:'RK3576', image:'qa.img',
        actor:'agent', status:'running', phase:'writing', progress:48, started:100, finished:null}];
      dispatchEvent(new Event('focus'));
    }""")
    expect(activity.get_by_role('progressbar')).to_have_attribute('value', '48')
    activity.get_by_role('button', name='烧录记录').click()
    expect(page.get_by_label('来源', exact=True)).to_have_value('agent')
    home.click()
    home_open.click()
    expect(port).to_have_value('18766')
    stop.press('Space')
    expect(start).to_be_enabled()
    expect(port).to_be_enabled()
    home.click()
    expect(home_open).to_be_enabled()
    home_open.click()
    expect(page.get_by_role('button', name='复制令牌')).to_be_disabled()
    lan.click()
    expect(lan).to_be_checked()
    expect(navigation.get_by_role('button', name='返回工作台', exact=True)).to_have_count(0)
    home.click()
    page.reload()
    mcp.click()
    expect(lan).to_be_checked()
    expect(startup).not_to_be_checked()
    expect(port).to_have_value('18766')
    expect(copy_connection).to_be_disabled()
    lan.click()
    expect(lan).not_to_be_checked()
    port.fill('19876')
    start.click()
    expect(stop).to_be_enabled()
    stop.click()
    expect(start).to_be_enabled()
    page.evaluate("localStorage.qaFirstUsePending = '1'")
    page.reload()
    page.get_by_test_id('first-launch-start').click()
    mcp.click()
    expect(startup).not_to_be_checked()
    expect(port).to_have_value('19876')
    expect(start).to_be_enabled()
    results.append('关闭自启动和模拟保留数据重装后，手动监听端口保持不变')
    start.click()
    expect(stop).to_be_enabled()
    reveal = page.get_by_role('button', name='显示令牌')
    token = page.get_by_label('Bearer 令牌')
    reset = page.get_by_role('button', name='重置令牌', exact=True)
    dialog = page.get_by_role('dialog', name='重置 MCP 令牌？')
    confirm = dialog.get_by_role('button', name='确认重置')
    reveal.click()
    expect(token).to_have_value('qa-test-token-18766')
    reset.click()
    dialog.get_by_role('button', name='取消').click()
    expect(dialog).not_to_be_visible()
    assert not page.evaluate("pageFixture.calls.includes('station_mcp_reset_token')")
    page.evaluate("pageFixture.tokenResetError = '无法访问系统凭据库'")
    reset.click()
    confirm.click()
    expect(page.get_by_role('alert').filter(has_text='无法访问系统凭据库')).to_be_visible()
    expect(token).to_have_value('qa-test-token-18766')
    page.evaluate('pageFixture.tokenResetError = null')
    reset.click()
    confirm.click()
    expect(page.get_by_text('令牌已重置，请更新 Agent 连接。')).to_be_visible()
    expect(token).to_have_attribute('type', 'password')
    expect(page.get_by_label('连接地址', exact=True)).to_have_value('http://127.0.0.1:19876/mcp')
    reveal.click()
    expect(token).to_have_value('qa-rotated-1')
    stop.click()
    expect(start).to_be_enabled()
    page.reload()
    mcp.click()
    start.click()
    reveal.click()
    expect(token).to_have_value('qa-rotated-1')
    stop.click()
    reset.click()
    confirm.click()
    expect(page.get_by_text('令牌已重置，启动服务后可复制。')).to_be_visible()
    expect(copy_connection).to_be_disabled()
    start.click()
    reveal.click()
    expect(token).to_have_value('qa-rotated-2')
    stop.click()
    expect(start).to_be_enabled()
    results.append('令牌跨端口和重启复用，取消及失败保留旧值，在线及停服重置成功')
    home.click()
    results.append('MCP 工作台引导入口、接口页启停和复制，含局域网切换、实时进度和 Agent 记录筛选')


def test_factory_batch(page, results):
    def button(name):
        return page.get_by_role('button', name=name, exact=True)
    button('批量烧录').click()
    button('新建配置').click()
    page.get_by_label('产品名称').fill('A1 原厂')
    chip = page.locator('.batch-chip-picker summary')
    chip.click()
    page.get_by_role('searchbox', name='搜索芯片型号或板名').press('Escape')
    expect(chip).to_be_focused()
    chip.click()
    page.get_by_role('group', name='芯片厂商列表').get_by_text('全志', exact=True).click()
    button('V 系列').click()
    button('V861').click()
    expect(chip).to_contain_text('V861')
    chip.click()
    search = page.get_by_role('searchbox', name='搜索芯片型号或板名')
    search.fill('dshanpi a1')
    search.press('Enter')
    expect(chip).to_contain_text('RK3576 · DshanPI-A1')
    page.get_by_label('目标介质').select_option('eMMC')
    page.get_by_label('烧录方式').select_option('rk-update')
    page.evaluate("pageFixture.nextFile='C:/qa/update.img'")
    button('选择镜像').click()
    button('保存配置').click()
    expect(page.get_by_role('combobox', name='本批产品')).to_have_value('A1 原厂')
    expect(button('绑定工位')).to_have_count(0)
    expect(page.get_by_role('heading', name='设备进度', exact=True)).to_be_visible()
    expect(page.get_by_text('50 个烧录位', exact=True)).to_be_visible()
    expect(page.get_by_role('progressbar')).to_have_count(50)
    expect(page.get_by_role('article', name='烧录位 01', exact=True).locator('strong')).to_have_text('01')
    button('增加烧录位').click()
    quantity = page.get_by_role('spinbutton', name='新增烧录位数')
    quantity.fill('0')
    expect(button('确认增加')).to_be_disabled()
    quantity.fill('10')
    button('增加到 60 个烧录位').click()
    expect(page.get_by_role('progressbar')).to_have_count(60)
    button('开启插入即烧').click()
    expect(page.get_by_text('请等初次检测结束后再插入设备。')).to_be_visible()
    page.evaluate("""() => {
      pageFixture.stationBatch.ready = true;
      Object.assign(pageFixture.stationBatch.slots['工位 01'], {status:'success'});
      Object.assign(pageFixture.stationBatch.slots['工位 02'], {status:'failed'});
      Object.assign(pageFixture.stationBatch.slots['工位 50'], {status:'running', progress:62});
    }""")
    expect(page.get_by_role('article', name='烧录位 01')).to_have_attribute('data-status', 'success')
    expect(page.get_by_role('progressbar', name='烧录位 01 烧录进度')).to_have_attribute('value', '100')
    expect(page.get_by_role('progressbar', name='烧录位 50 烧录进度')).to_have_attribute('value', '62')
    summary = page.get_by_role('group', name='当前设备状态')
    expect(summary).to_contain_text('烧录中 1')
    expect(summary).to_contain_text('成功 1')
    expect(summary).to_contain_text('失败或中断 1')
    button('增加烧录位').click()
    quantity.fill('41')
    button('增加到 101 个烧录位').click()
    expect(page.get_by_role('progressbar')).to_have_count(101)
    expect(page.get_by_role('progressbar', name='烧录位 50 烧录进度')).to_have_attribute('value', '62')
    expect(page.get_by_role('article', name='烧录位 101', exact=True)).to_have_attribute('data-status', 'waiting')
    button('减少烧录位').click()
    reduction = page.get_by_role('spinbutton', name='减少烧录位数')
    reduction.fill('52')
    expect(button('确认减少')).to_be_disabled()
    reduction.fill('51')
    button('减少到 50 个烧录位').click()
    expect(page.get_by_role('progressbar')).to_have_count(50)
    expect(page.get_by_role('progressbar', name='烧录位 50 烧录进度')).to_have_attribute('value', '62')
    expect(button('减少烧录位')).to_be_disabled()
    button('停止接收新设备').click()
    expect(page.get_by_text('等待当前烧录完成…')).to_be_visible()
    page.evaluate('pageFixture.stationBatch=null')
    expect(button('开启插入即烧')).to_be_enabled()
    button('减少烧录位').click()
    reduction.fill('10')
    button('减少到 40 个烧录位').click()
    expect(page.get_by_role('progressbar')).to_have_count(40)
    assert 'workbench_start_flash' not in page.evaluate('pageFixture.calls')
    page.reload()
    button('批量烧录').click()
    expect(page.get_by_role('progressbar')).to_have_count(40)
    page.evaluate("sessionStorage.removeItem('qaBatchCapacity')")
    button('工作台概览').click()
    page.reload()
    results.append('设备进度默认 50 个烧录位，可增减并记住数量，保留在用设备的进度')


def test_saved_platforms(page, results):
    navigation = page.get_by_role('navigation', name='工作台导航')
    home = navigation.get_by_role('button', name='工作台概览', exact=True)
    saved = page.get_by_role('region', name='已保存的烧录配置')
    shortcuts = saved.locator('.saved-platform-open')
    menu = saved.locator('.saved-platform-menu summary')
    capacity_dialog = page.get_by_role('dialog', name='调整保存上限')
    capacity = capacity_dialog.get_by_role('textbox', name='保存上限')
    entries = page.locator('.home-entry-stack')
    upper, lower = (card.bounding_box() for card in entries.locator('.home-entry').all())
    assert abs(upper['width'] - lower['width']) <= 1
    assert abs(upper['height'] - lower['height']) <= 1
    assert abs(upper['x'] - lower['x']) <= 1 and lower['y'] >= upper['y'] + upper['height']
    for before, after in [('10', '11'), ('11', '10')]:
        menu.click()
        saved.get_by_role('button', name='调整保存上限').click()
        expect(capacity).to_have_value(before)
        capacity.fill(after)
        capacity_dialog.get_by_role('button', name='保存', exact=True).click()
        expect(capacity_dialog).to_have_count(0)
    header = page.locator('.studio-shell > .studio-header')
    topbar = header.inner_text()
    page.get_by_role('button', name='进入烧录向导', exact=True).click()
    expect(header).to_have_text(topbar, use_inner_text=True)
    expect(header.get_by_role('button', name='返回工作台')).to_have_count(0)
    expect(page.get_by_role('navigation', name='烧录步骤')).to_be_visible()
    expect(navigation.get_by_role('button', name='单台烧录', exact=True)).to_have_attribute('aria-current', 'page')
    expect(home).to_be_visible()
    card = page.get_by_role('button', name='TF / SD 直接写卡')
    grid = page.locator('.maker-grid').bounding_box()
    assert card.bounding_box()['y'] >= grid['y'] + grid['height']
    card.click()
    expect(page.get_by_role('region', name='选择 SD 整盘镜像')).to_be_visible()
    page.get_by_role('button', name='选择开发板', exact=True).click()
    page.locator('.maker-grid').get_by_role('button', name='瑞芯微', exact=True).click()
    page.locator('[data-model="RK3576"]').click()
    page.locator('[data-medium="eMMC"]').click()
    page.get_by_label('具体板型', exact=True).fill('DshanPI-A1')
    page.locator('.v2-foot-actions .v2-primary').click()
    home.click()
    expect(shortcuts).to_have_count(2)
    stack_box = entries.bounding_box()
    saved_box = saved.bounding_box()
    if stack_box['x'] + stack_box['width'] <= saved_box['x']:
        assert abs(stack_box['width'] - saved_box['width']) <= 1
        assert abs(stack_box['height'] - saved_box['height']) <= 1
    assert page.locator('.flash-home').evaluate("""(home) => {
      const main = home.querySelector('.flash-home-main');
      const cards = home.querySelector('.home-methods').getBoundingClientRect();
      const preview = home.querySelector('.product-catalog').getBoundingClientRect();
      return main.scrollHeight > main.clientHeight + 1 ||
        Math.abs(preview.top - cards.bottom - parseFloat(getComputedStyle(home).rowGap)) <= 1;
    }""")
    footer = saved.locator('.saved-platform-list + .saved-platform-footer')
    menu.click()
    footer.get_by_role('button', name='添加配置').click()
    expect(page.get_by_role('navigation', name='配置步骤').get_by_role('button')).to_have_count(2)
    page.locator('.maker-grid').get_by_role('button', name='瑞芯微', exact=True).click()
    page.locator('[data-model="RK3576"]').click()
    page.locator('[data-medium="eMMC"]').click()
    page.get_by_label('具体板型', exact=True).fill('RK3576 测试板')
    page.get_by_role('button', name='保存平台配置').click()
    expect(shortcuts).to_have_count(3)
    row = shortcuts.filter(has_text='RK3576 测试板')
    bounds = row.bounding_box()
    x, y = bounds['x'] + bounds['width'] - 16, bounds['y'] + bounds['height'] / 2
    page.mouse.move(x, y)
    page.mouse.down()
    page.mouse.move(x - 155, y, steps=10)
    page.mouse.up()
    expect(shortcuts).to_have_count(2)
    page.reload()
    shortcuts.filter(has_text='DshanPI-A1').click()
    expect(page.locator('.image-target-summary')).to_contain_text('DshanPI-A1')
    expect(page.locator('.image-target-summary')).to_contain_text('eMMC')
    expect(page.locator('.studio-wizard')).to_have_attribute('data-step', '2')
    expect(page.locator('#v2-step-1')).to_contain_text('Rockchip')
    expect(page.locator('#v2-step-2')).to_contain_text('DshanPI-A1')
    expect(header).to_have_text(topbar, use_inner_text=True)
    page.locator('.vendor-switch').get_by_role('button', name='主线 eMMC 整盘').click()
    for slot, path in [('loader', 'C:/qa/saved-a1-loader.bin'), ('image', 'C:/qa/saved-a1.img')]:
        page.evaluate('p => pageFixture.nextFile = p', path)
        page.locator(f'.vendor-file[data-imager-drop="{slot}"]').get_by_role('button').click()
    page.wait_for_function("""JSON.parse(localStorage.getItem('lynx-imager.basic.local-files.v2') || '[]')
      .some(f => f.path === 'C:/qa/saved-a1.img' && f.loaderPath === 'C:/qa/saved-a1-loader.bin')""")
    page.reload()
    home.click()
    shortcuts.filter(has_text='DshanPI-A1').click()
    expect(page.get_by_role('button', name='厂商 update.img')).to_have_attribute('aria-pressed', 'true')
    page.get_by_role('button', name='主线 eMMC 整盘').click()
    page.locator('#v2-step-1').click()
    page.locator('#v2-step-4').click()
    review = page.get_by_role('region', name='确认烧录')
    for text in ('DshanPI-A1', 'saved-a1.img', 'saved-a1-loader.bin', '瑞芯微主线 eMMC 整盘'):
        expect(review).to_contain_text(text)
    expect(page.locator('#v2-confirm-flash')).to_be_disabled()
    page.locator('#v2-step-1').click()
    page.locator('.maker-grid').get_by_role('button', name='全志').click()
    expect(page.locator('#v2-step-3')).to_be_disabled()
    expect(page.locator('#v2-step-4')).to_be_disabled()
    assert 'workbench_start_flash' not in page.evaluate('pageFixture.calls')
    home.click()
    expect(shortcuts).to_have_count(2)
    menu.click()
    saved.get_by_role('button', name='批量删除', exact=True).click()
    deletion = page.get_by_role('dialog', name='批量删除配置')
    confirm = deletion.get_by_role('button', name='删除所选')
    expect(confirm).to_be_disabled()
    deletion.get_by_role('checkbox', name='全选').check()
    confirm.click()
    expect(shortcuts).to_have_count(0)
    page.reload()
    expect(shortcuts).to_have_count(0)
    results.append('工作台三点菜单可设置上限、添加和批量删除，配置可跨重启恢复并直接进入镜像选择')


def test_saved_platform_scroll(page, results):
    key = 'lynx-imager.saved-platforms.v1'
    previous = page.evaluate("key => localStorage.getItem(key)", key)
    platforms = [{'model': 'RK3576', 'medium': 'eMMC', 'boardVariant': f'RK3576 · {i}'} for i in range(1, 21)]
    page.evaluate("([key, items]) => localStorage.setItem(key, JSON.stringify({capacity: 20, items}))", [key, platforms])
    page.reload()
    viewport = page.locator('.saved-platform-list')
    expect(viewport.get_by_role('button')).to_have_count(20)
    sample = """async (el, delta) => {
      const list = el.querySelector('ul');
      const range = el.scrollHeight;
      el.scrollBy(0, delta);
      let min = 0, max = 0;
      const start = performance.now();
      while (performance.now() - start < 1500) {
        await new Promise(requestAnimationFrame);
        const matrix = list.style.transform ? new DOMMatrix(getComputedStyle(list).transform) : new DOMMatrix();
        const angle = Math.atan(matrix.b) * 180 / Math.PI;
        min = Math.min(min, angle); max = Math.max(max, angle);
        if (Math.abs(angle) > 10.01 || Math.abs(matrix.d - (1 + .006 * Math.abs(angle))) > .001)
          throw Error('倾斜角或拉伸比例超出范围');
        if (el.scrollHeight !== range) throw Error('动效改变了滚动范围');
        if ((min < 0 || max > 0) && !list.style.transform) break;
      }
      return {min, max, rest: !list.style.transform};
    }"""
    try:
        page.emulate_media(reduced_motion='no-preference')
        down = viewport.evaluate(sample, 240)
        up = viewport.evaluate(sample, -240)
        assert down['min'] < -1 and up['max'] > 1 and down['rest'] and up['rest'], (down, up)
        page.emulate_media(reduced_motion='reduce')
        reduced = viewport.evaluate(sample, 240)
        assert reduced['min'] == reduced['max'] == 0 and reduced['rest'], reduced
        assert viewport.evaluate('el => el.scrollTop') > 0
    finally:
        page.emulate_media(reduced_motion='no-preference')
        page.evaluate("([key, value]) => value === null ? localStorage.removeItem(key) : localStorage.setItem(key, value)", [key, previous])
        page.reload()
    results.append('已保存配置列表随滚动方向倾斜、停止后回正，减少动态效果时保留原生滚动')


def test_write(page, outcome, results, capture):
    """Drive the normal vendor flow; file inspection, USB, and progress are fixtures."""
    next_step = page.locator('.v2-foot-actions .v2-primary, #v2-confirm-flash')
    page.locator('.maker-grid').get_by_role('button', name='瑞芯微', exact=True).click()
    page.locator('.target-families').get_by_role('button', name='RK35 系列').click()
    page.locator('[data-model="RK3588"]').click()
    page.locator('[data-medium="eMMC"]').click()
    page.locator('.v2c-select-model select').select_option(label='RK3588-EVB1')
    next_step.click()
    page.evaluate("""() => {
        pageFixture.nextFile='C:/qa/rockchip-update.img';
        pageFixture.devices=[{id:7,boardUid:'qa-rk',name:'QA-RK3588',chipVendor:'rockchip',
          usbBinding:'1:10.2',flasherKind:'openrockcli',flasherArgs:'[]',serialPort:'',baudRate:115200}];
    }""")
    if outcome == 'success':
        page.evaluate("""() => {
            const slow = pageFixture.slowImage = {path:pageFixture.nextFile, reads:0};
            slow.pending = new Promise(resolve => { slow.finish = resolve });
        }""")
        page.get_by_role('button',name='选择文件',exact=True).click()
    else:
        expect(page.get_by_role('button',name='更换文件',exact=True)).to_be_visible()
        expect(page.locator('body')).to_contain_text('rockchip-update.img')
        assert 'plugin:dialog|open' not in page.evaluate('pageFixture.calls')
        results.append('重开同一 RK3588 配置后自动恢复镜像，无需再次选文件')
    expect(next_step).to_be_enabled()
    next_step.click()
    expect(page.locator('#v2-confirm-flash')).to_be_disabled()
    if outcome == 'success':
        area = page.get_by_role('region', name='检测设备')
        empty = area.get_by_text('未检测到烧录设备', exact=True)
        expect(empty).to_be_visible()
        page.evaluate("""pageFixture.usbScanError =
          'FLASHER_EXIT:1:Scanning USB devices... Error: scan failed (unsupported driver or operation) ROCKCHIP_USB_DRIVER_UNSUPPORTED: native Windows build requires rockusb.sys'""")
        area.get_by_role('button', name='重新检测').click()
        page.wait_for_function('pageFixture.usbScanErrors > 0')
        expect(area.get_by_role('button', name='重新检测')).to_be_enabled()
        expect(empty).to_be_visible()
        expect(area).not_to_contain_text('FLASHER_EXIT')
        expect(area.locator('.vi-empty')).not_to_have_attribute('data-error', 'true')
        expect(next_step).to_be_disabled()
        page.evaluate('pageFixture.usbScanError = null')
    page.evaluate("""pageFixture.usb=[{key:'1:10.2',flasherKind:'openrockcli',vid:0x2207,
        pid:0x350b,bus:1,port:'10.2',mode:'loader',chip:'RK3588',dfuAlternates:[]}]""")
    # Some drivers do not emit an arrival; discovery must also work through enumeration.
    target = page.locator('.vi-device').first
    radios = page.locator('.vi-device input[type=radio]')
    expect(radios.first).to_be_checked(timeout=8000)
    expect(next_step).to_be_enabled()
    emit = '''(event, port) => window.__TAURI_INTERNALS__.invoke('plugin:event|emit',
        {event:'usb-hotplug', payload:{event, port, busId:1, vendorId:0x2207, productId:0x350b}})'''
    page.evaluate('pageFixture.usb.push({...pageFixture.usb[0],key:"1:10.3",port:"10.3"})')
    page.evaluate('(' + emit + ')("arrived",3)')
    expect(page.locator('.vi-device')).to_have_count(2)
    expect(target.get_by_role('radio')).to_be_checked()
    radios.nth(1).check()
    page.evaluate('pageFixture.usb.reverse()')
    page.locator('.vi-bar').get_by_role('button',name='重新检测').click()
    expect(target).to_contain_text('端口 10.3')
    expect(radios.first).to_be_checked()
    page.evaluate('pageFixture.usb.shift()')
    page.evaluate('(' + emit + ')("left",3)')
    expect(radios).to_have_count(1)
    expect(target).to_contain_text('QA-RK3588')
    expect(radios.first).to_be_checked()
    page.evaluate('pageFixture.usb[0].mode="adb"')
    page.evaluate('(' + emit + ')("arrived",2)')
    expect(radios.first).to_be_disabled()
    expect(radios.first).not_to_be_checked()
    expect(next_step).to_be_disabled()
    page.evaluate('pageFixture.usb.push({...pageFixture.usb[0],mode:"maskrom",key:"1:10.3",port:"10.3"})')
    page.evaluate('(' + emit + ')("arrived",3)')
    expect(radios.nth(1)).to_be_checked()
    page.evaluate('pageFixture.usb=[{...pageFixture.usb[0],mode:"loader"}]')
    page.evaluate('(' + emit + ')("left",3)')
    expect(radios).to_have_count(1)
    expect(radios.first).to_be_checked()
    expect(next_step).to_be_enabled()
    capture('device-connection')
    review = page.get_by_role('region', name='确认烧录')
    expect(review).to_be_visible()
    expect(page.locator('dialog[open]')).to_have_count(0)
    start = page.locator('.v2w-confirm-actions .v2w-primary')
    reviewed = page.get_by_role('checkbox', name='我已核对目标设备和烧录范围')
    expect(reviewed).to_be_checked()
    expect(reviewed).to_be_in_viewport(ratio=1)
    assert reviewed.bounding_box()['y'] + reviewed.bounding_box()['height'] <= start.bounding_box()['y']
    reviewed.uncheck()
    expect(start).to_be_disabled()
    expect(page.get_by_role('button', name='返回选镜像')).to_be_enabled()
    reviewed.check()
    expect(start).to_be_enabled()
    expect(start).to_be_in_viewport(ratio=1)
    content = page.locator('.v2w-confirm-scroll')
    assert content.evaluate('''el => {
      const fieldset = el.closest('.v2-control-area');
      const region = el.closest('.v2w-region');
      return getComputedStyle(el).overflowY === 'auto' &&
        getComputedStyle(fieldset).overflowY === 'hidden' &&
        getComputedStyle(region).overflowY === 'visible';
    }''')
    before = start.bounding_box()
    content.evaluate('(el) => { el.scrollTop = el.scrollHeight }')
    after = start.bounding_box()
    assert before and after and all(abs(before[key] - after[key]) <= 1 for key in before), (before, after)
    content.evaluate('(el) => { el.scrollTop = 0 }')
    capture('flash-confirm')
    navigation = page.get_by_role('navigation', name='工作台导航')
    if outcome == 'success':
        single = navigation.get_by_role('button', name='单台烧录', exact=True)
        confirmed_facts = review.locator('.v2w-facts').inner_text()
        for name in ('工作台概览', '批量烧录', '烧录记录', '端口管理', 'MCP 接口'):
            workspace = navigation.get_by_role('button', name=name, exact=True)
            workspace.click()
            expect(workspace).to_have_attribute('aria-current', 'page')
            expect(review).to_be_hidden()
            single.click()
            expect(single).to_have_attribute('aria-current', 'page')
            expect(review).to_be_visible()
            expect(review.locator('.v2w-facts')).to_have_text(confirmed_facts, use_inner_text=True)
            expect(start).to_be_enabled()
        results.append('等待确认时可切换左侧五个功能，并返回原设备、镜像及确认步骤')
    start.click()
    reminder = page.get_by_role('dialog', name='核对设备与备份')
    expect(reminder.get_by_role('checkbox', name='记住我的选择，下次不再提示')).not_to_be_checked()
    assert 'workbench_start_flash' not in page.evaluate('pageFixture.calls')
    reminder.get_by_role('button', name='取消', exact=True).click()
    expect(reminder).to_have_count(0)
    expect(start).to_be_focused()
    start.click()
    reminder.get_by_role('button', name='确认', exact=True).click()
    expect(page.locator('.v2w-running')).to_be_visible()
    if outcome == 'success':
        expect(page.get_by_role('region', name='烧录准备')).to_contain_text('正在检查镜像和设备')
        assert 'workbench_start_flash' not in page.evaluate('pageFixture.calls')
        page.evaluate('pageFixture.slowImage.finish()')
    page.wait_for_function("pageFixture.calls.includes('workbench_start_flash')")
    navigation.get_by_role('button', name='工作台概览', exact=True).click()
    shortcuts = page.get_by_role('region', name='已保存的烧录配置').locator('.saved-platform-open')
    expect(shortcuts.first).to_be_disabled()
    page.get_by_role('button', name='进入烧录向导', exact=True).click()
    expect(page.locator('.v2w-running')).to_be_visible()
    page.evaluate("""Object.assign(pageFixture.tasks[0],{phase:'writing',progressPct:37,
      details:{phase:'writing',writeState:'running',progressPct:37,outputTail:['QA_WRITE']}})""")
    expect(page.locator('.v2w-running')).to_contain_text('37%')
    steps = page.get_by_role('navigation', name='烧录步骤').get_by_role('button')
    expect(steps).to_have_count(4)
    for button in steps.all():
        expect(button).to_be_disabled()
    capture('flash-running')
    page.evaluate("""status => Object.assign(pageFixture.tasks[0],{status,phase:'finished',
        finishedAt:150,progressPct:100,details:{writeState:'success',verifyState:status,
        bootVerifyState:'not_verified',outputTail:['QA_END']}})""", outcome)
    if outcome=='success':
        actions = page.get_by_role('group', name='烧录完成操作')
        buttons = actions.get_by_role('button')
        expect(buttons).to_have_count(4)
        for button in steps.all():
            expect(button).to_be_enabled()
        pane = page.locator('.v2w-done')
        before = actions.bounding_box()
        for at_end in (False, True):
            pane.evaluate('(el, end) => { el.scrollTop = end ? el.scrollHeight : 0 }', at_end)
            for button in buttons.all():
                expect(button).to_be_in_viewport(ratio=1)
            after = actions.bounding_box()
            assert before and after and abs(before['y'] - after['y']) <= 1, (before, after)
            assert pane.evaluate('el => el.getBoundingClientRect().bottom') <= after['y'] + 1
        expect(page.get_by_text('烧写完成，启动待验证',exact=True)).to_be_visible()
        pane.evaluate('el => { el.scrollTop = 0 }')
        capture('flash-success')
        page.locator('.v2w-success-actions').get_by_role('button',name='查看任务报告').click()
        expect(page.locator('.imager-records')).to_contain_text('qa-flash')
        page.keyboard.press('Escape')
        navigation.get_by_role('button', name='端口管理', exact=True).click()
        expect(page.get_by_role('heading', name='最近单台烧录')).to_have_count(0)
        bound = page.get_by_role('region', name=re.compile(r'^烧录端口'))
        expect(bound).to_contain_text('RK3588-EVB1')
        expect(bound).to_contain_text('eMMC')
        assert page.evaluate("Object.values(pageFixture.stationRecipes).some(r => r.model === 'RK3588-EVB1' && r.chipModel === 'RK3588')")
        navigation.get_by_role('button', name='单台烧录', exact=True).click()
        actions.get_by_role('button', name='切换芯片平台').click()
        expect(page.locator('#v2-step-1')).to_have_attribute('aria-current', 'step')
        expect(page.locator('#v2-step-3')).to_be_disabled()
        expect(page.locator('#v2-step-4')).to_be_disabled()
        page.locator('.maker-grid').get_by_role('button', name='全志', exact=True).click()
        expect(page.locator('#v2-step-1')).to_contain_text('Allwinner')
        expect(page.locator('#v2-step-2')).not_to_contain_text('RK3588')
    else:
        expect(page.locator('.v2w-failure-actions')).to_be_visible()
        capture('flash-failure')
        page.locator('.v2w-failure-actions').get_by_role('button',name='重新检测设备').click()
        expect(page.locator('.v2-basic')).to_have_attribute('data-step','3')
    assert page.evaluate("pageFixture.calls.filter(c=>c==='workbench_start_flash').length")==1
    results.append('RK 厂商包：指纹、设备重检、预检、确认、写入进度与'+
                   ('完成后打开报告' if outcome=='success' else '失败后返回检测'))


def test_last_successful_image(page, results):
    factory = page.get_by_role('button', name='厂商 update.img', exact=True)
    mainline = page.get_by_role('button', name='主线 eMMC 整盘', exact=True)
    next_step = page.locator('.v2-foot-actions .v2-primary')
    image = page.locator('.vendor-file[data-imager-drop="image"]')
    loader = page.locator('.vendor-file[data-imager-drop="loader"]')

    def open_board():
        page.reload()
        page.get_by_role('navigation', name='工作台导航').get_by_role('button', name='单台烧录').click()
        page.locator('.maker-grid').get_by_role('button', name='瑞芯微').click()
        page.locator('[data-model="RK3576"]').click()
        page.locator('[data-medium="eMMC"]').click()
        page.get_by_label('具体板型', exact=True).fill('QA 路线记忆')
        next_step.click()

    def pick(slot, filename):
        page.evaluate('p => pageFixture.nextFile = p', 'C:/qa/' + filename)
        slot.get_by_role('button').click()
        expect(slot).to_contain_text(filename)

    def finish(status, button):
        page.evaluate("""pageFixture.usb=[{key:'1:2',flasherKind:'openrockcli',vid:0x2207,
          pid:0x350e,bus:1,port:'2',mode:'loader',chip:'RK3576',dfuAlternates:[]}]""")
        next_step.click()
        page.locator('#v2-confirm-flash').click()
        page.get_by_role('dialog').get_by_role('button', name=button, exact=True).click()
        page.wait_for_function("pageFixture.tasks.some(t => t.taskId === 'qa-flash')")
        page.evaluate("s => Object.assign(pageFixture.tasks[0], {status:s, phase:'finished', finishedAt:151})", status)
        expect(page.locator('.v2w-success-actions' if status == 'success' else '.v2w-failure-actions')).to_be_visible()

    open_board()
    expect(factory).to_have_attribute('aria-pressed', 'true')
    mainline.click()
    pick(loader, 'qa-ram.bin')
    pick(image, 'mainline.img')
    finish('success', '擦除并烧录')
    open_board()
    expect(mainline).to_have_attribute('aria-pressed', 'true')
    expect(image).to_contain_text('mainline.img')
    expect(loader).to_contain_text('qa-ram.bin')
    factory.click()
    pick(image, 'failed-update.img')
    finish('failed', '确认')
    open_board()
    expect(mainline).to_have_attribute('aria-pressed', 'true')
    expect(image).to_contain_text('mainline.img')
    factory.click()
    pick(image, 'factory-update.img')
    finish('success', '确认')
    open_board()
    expect(factory).to_have_attribute('aria-pressed', 'true')
    expect(image).to_contain_text('factory-update.img')
    pick(image, 'only-picked.img')
    open_board()
    expect(image).to_contain_text('factory-update.img')
    results.append('单台烧录按上次成功任务恢复厂商包或主线镜像及 Loader，失败和仅选文件不覆盖')


def test_reselect_local_image(page, results):
    page.evaluate("""() => {
        const board = {model:'F101', medium:'SPI NOR', boardVariant:''};
        localStorage['lynx-imager.saved-platforms.v1'] = JSON.stringify({items:[board],capacity:10});
        const scope = JSON.stringify([board.model, board.medium, board.model]);
        localStorage['lynx-imager.last-flash.v1.' + scope] = JSON.stringify({
            route:'mainline_spinor', path:'C:/qa/06_bilibili-full.img', loaderPath:'C:/qa/loader.img'
        });
    }""")
    page.reload()
    # Allow the saved files to render before the asynchronous image layout arrives.
    page.evaluate("""() => {
        pageFixture.slowImage = {
            path:'C:/qa/06_bilibili-full.img', reads:0,
            pending:new Promise(resolve => pageFixture.finishRead = resolve)
        };
    }""")
    page.locator('.saved-platform-open').filter(has_text='F101').click()
    step = page.locator('#v2-step-3')
    local = page.locator('.v2c-tabs').get_by_role('button', name='本地文件')
    next_step = page.locator('.v2-foot-actions .v2-primary')
    files = page.locator('.imager-image-line')

    def opens():
        return page.evaluate("pageFixture.calls.filter(c => c === 'plugin:dialog|open').length")

    page.wait_for_function("pageFixture.slowImage.reads > 0")
    replace = page.get_by_role('button', name='更换系统镜像…')
    expect(replace).to_be_visible()
    page.evaluate('pageFixture.finishRead()')
    expect(page.locator('.img-layout')).to_be_visible()
    expect(replace).to_be_visible()
    expect(page.get_by_role('button', name='更换引导包…')).to_be_visible()
    expect(step).to_contain_text('06_bilibili-full.img')
    expect(next_step).to_be_enabled()
    next_step.click()
    expect(page.locator('#v2-step-4')).to_have_attribute('aria-current', 'step')
    step.click()
    page.locator('.v2c-tabs').get_by_role('button', name='最近使用').click()
    local.click()
    assert opens() == 0

    # Cancelling the dialog must leave both restored files and the selected route intact.
    local.click()
    assert opens() == 1
    assert page.evaluate('pageFixture.lastDialog.defaultPath') == 'C:/qa/'
    expect(step).to_contain_text('06_bilibili-full.img')
    expect(files.last).to_contain_text('loader.img')
    expect(page.locator('input[value="mainline_spinor"]')).to_be_checked()
    expect(next_step).to_be_enabled()

    page.evaluate("pageFixture.nextFile = 'C:/qa/system.img'")
    step.click()
    expect(step).to_contain_text('system.img')
    expect(files.first).to_contain_text('system.img')
    expect(files.last).to_contain_text('loader.img')
    expect(next_step).to_be_enabled()
    assert opens() == 2
    results.append('F101 恢复上次镜像后可重新点击本地文件或系统镜像，取消保留原文件，换镜像保留引导包')


def test_k230_medium(page, results):
    page.reload()
    page.get_by_role('navigation', name='工作台导航').get_by_role('button', name='单台烧录').click()
    page.locator('.maker-grid').get_by_role('button', name='嘉楠').click()
    page.locator('[data-model="K230"]').click()
    page.evaluate("""pageFixture.usb=[3,4].map(p=>({key:'1:'+p,flasherKind:'k230',vid:0x29f1,
        pid:0x0230,bus:1,port:String(p),mode:'bootrom / loader',chip:'K230',dfuAlternates:[]}))""")
    next_step = page.locator('.v2-foot-actions .v2-primary')
    confirm = page.locator('#v2-confirm-flash')
    devices = page.locator('.vi-device')
    storage = page.locator('.v2w-confirm-panel .v2w-facts > div').filter(has_text='目标存储')
    for medium, route, filename in [
        ('eMMC', 'KDImage 分区包', 'test.kdimg'),
        ('SD', 'RAW 整盘', 'test.img'),
    ]:
        page.locator(f'[data-medium="{medium}"]').click()
        next_step.click()
        page.get_by_role('button', name=route, exact=True).click()
        page.evaluate("name => pageFixture.nextFile = 'C:/qa/' + name", filename)
        page.locator('.vendor-file[data-imager-drop="image"] button').click()
        next_step.click()
        expect(devices).to_have_count(2)
        for row in devices.all():
            row.click()
            expect(row.get_by_role('radio')).to_be_checked()
            expect(page.locator('.vendor-field select')).to_have_count(0)
            expect(storage.locator('dd')).to_have_text(medium)
            expect(confirm).to_be_enabled()
        if medium == 'eMMC':
            page.locator('#v2-step-2').click()
    assert 'workbench_start_flash' not in page.evaluate('pageFixture.calls')
    confirm.click()
    page.get_by_role('dialog', name='核对设备与备份').get_by_role('button', name='确认', exact=True).click()
    page.wait_for_function('!!pageFixture.singleFlash')
    call = page.evaluate('pageFixture.singleFlash')
    assert call['singlePort']['medium'] == 'SD' and call['singlePort']['key'] == '1:4'
    assert call['options']['vendorSetup'] == {'route': 'k230-raw', 'medium': 'sdcard', 'targetKey': '1:4'}
    results.append('K230 沿用开发板介质，返回修改后以新介质和当前 USB 端口提交')


def test_emmc_families(page, results, capture):
    next_step = page.locator('.v2-foot-actions .v2-primary')
    for vendor, expected_count, default in [
        ('全志', 47, None), ('瑞芯微', 30, '厂商 update.img'), ('恩智浦', 3, 'UUU 脚本'),
        ('意法半导体', 2, 'DfuSe 容器'), ('嘉楠', 1, 'KDImage 分区包'),
    ]:
        page.locator('#v2-step-1').click()
        page.locator('.maker-grid').get_by_role('button', name=vendor, exact=True).click()
        families = page.locator('.target-families button')
        checked = set()
        for index in range(families.count()):
            families.nth(index).click()
            rows = page.locator('.target-models [data-model]')
            names = rows.evaluate_all("els => els.map(el => el.dataset.model)")
            if vendor == '瑞芯微' and index == 0:
                assert names[0] == 'RK3576', names
            if index == 0 and vendor in ('全志', '瑞芯微'):
                capture('allwinner-emmc-models' if vendor == '全志' else 'rockchip-emmc-models')
            for model in names:
                row = page.locator(f'[data-model="{model}"]')
                media = row.locator('.target-model-media')
                expect(media if media.count() else page.locator('.target-series-spec .target-model-media')).to_contain_text('eMMC')
                row.click()
                expect(page.locator('#v2-step-3')).to_be_disabled()
                for extra in {'F101': ['SPI NOR'], 'T113': ['SPI NAND'], 'K230': ['SPI NOR', 'SPI NAND']}.get(model, []):
                    page.locator(f'[data-medium="{extra}"]').click()
                    next_step.click()
                    if vendor == '全志':
                        expect(page.locator('input[value="vendor"]')).to_be_checked()
                    else:
                        expect(page.get_by_role('button', name=default, exact=True)).to_have_attribute('aria-pressed', 'true')
                    page.locator('#v2-step-2').click()
                page.locator('[data-medium="eMMC"]').click()
                next_step.click()
                summary = page.locator('.image-target-summary')
                expect(summary).to_contain_text(model)
                expect(summary).to_contain_text('eMMC')
                if vendor == '全志':
                    expect(page.locator('input[value="vendor"]')).to_be_checked()
                    expect(page.locator('input[value="mainline_emmc"]')).to_be_enabled()
                else:
                    expect(page.get_by_role('button', name=default, exact=True)).to_have_attribute('aria-pressed', 'true')
                page.locator('#v2-step-2').click()
                page.get_by_role('button', name='返回型号列表').click()
                checked.add(model)
        assert len(checked) == expected_count, (vendor, checked)
        results.append(f'{vendor} {len(checked)} 款型号的 eMMC 默认路线已核对')


def test_target_matrix(page, results):
    expected = {
        'T113': ('SPI NAND', 'eMMC'), 'T153': ('eMMC',), 'F101': ('SPI NOR', 'eMMC'),
        'RK3576': ('eMMC',), 'RK3588': ('eMMC',), 'RK3588S': ('eMMC',),
        'i.MX6ULL': ('eMMC', 'SD'), 'i.MX8': ('eMMC', 'SD'), 'i.MX9': ('eMMC', 'SD'),
        'STM32MP1': ('eMMC', 'SD'), 'STM32MP157': ('eMMC', 'SD'),
        'K230': ('SPI NOR', 'SPI NAND', 'eMMC', 'SD'),
    }
    next_step = page.locator('.v2-foot-actions .v2-primary')
    blocked = []
    expected['RK3568'] = ('eMMC',)
    for chip, supported in expected.items():
        supported = tuple(set(supported) | {'SD'})
        page.get_by_role('searchbox', name='搜索芯片型号或板名').fill(chip)
        page.locator(f'[data-model="{chip}"]').click()
        expect(next_step).to_be_disabled()
        for medium in ('SPI NOR', 'SPI NAND', 'eMMC', 'SD'):
            option = page.locator(f'[data-medium="{medium}"]')
            if medium not in supported:
                expect(option).to_be_disabled()
                continue
            option.click()
            if next_step.is_disabled():
                blocked.append((chip, medium))
                continue
            next_step.click()
            summary = page.locator('.image-target-summary')
            expect(summary).to_contain_text(medium)
            expect(summary.locator('strong')).to_contain_text(chip)
            if page.locator('.card-writer').count():
                reader_next = page.get_by_role('button', name='下一步：选择读卡器')
                if chip == 'RK3576':
                    expect(page.locator('.card-writer')).to_contain_text('card.img.xz')
                    expect(reader_next).to_be_enabled()
                else:
                    expect(reader_next).to_be_disabled()
            else:
                expect(next_step).to_be_disabled()
            page.locator('#v2-step-2').click()
            expect(option).to_have_attribute('aria-pressed', 'true')
    assert not blocked, f'已选择受支持介质却不能继续：{blocked}'
    results.append(f'{len(expected)} 个芯片、{sum(map(len, expected.values()))} 种可用组合：板名留空进入选镜像，返回后目标一致，其余介质禁用')


def test_rk_file_drops(page):
    loader = page.locator('.vendor-file[data-imager-drop="loader"]')
    image = page.locator('.vendor-file[data-imager-drop="image"]')
    expect(loader).to_be_visible()
    assert loader.bounding_box()['y'] + loader.bounding_box()['height'] <= image.bounding_box()['y']

    def drop(slot, path):
        slot.scroll_into_view_if_needed()
        slot.evaluate("""(el, path) => {
          const {x, y, width, height} = el.getBoundingClientRect();
          const position = { x: (x + width / 2) * devicePixelRatio, y: (y + height / 2) * devicePixelRatio };
          return window.__TAURI_INTERNALS__.invoke('plugin:event|emit', {
            event: 'tauri://drag-drop', payload: { paths: [path], position }
          });
        }""", path)

    previous_image = image.locator('strong').get_attribute('title')
    drop(loader, 'C:/qa/rk-ram-loader.bin')
    expect(loader.locator('strong')).to_have_attribute('title', 'C:/qa/rk-ram-loader.bin')
    expect(image.locator('strong')).to_have_attribute('title', previous_image)
    for name in ('first.img', 'replacement.img.gz'):
        drop(image, 'C:/qa/' + name)
        expect(image.locator('strong')).to_have_text(name)
        expect(loader.locator('strong')).to_have_text('rk-ram-loader.bin')

    page.evaluate("""() => {
        const slow = pageFixture.slowImage = {path:'C:/qa/slow.img', reads:0};
        slow.pending = new Promise(resolve => { slow.finish = resolve });
        pageFixture.nextFile = slow.path;
        pageFixture.usb = [{key:'1:2',flasherKind:'openrockcli',vid:0x2207,pid:0x350e,
            bus:1,port:'2',mode:'maskrom',chip:'RK3576',dfuAlternates:[]}];
    }""")
    image.get_by_role('button', name='更换文件').click()
    page.wait_for_function('pageFixture.slowImage.reads === 1')
    hint = page.locator('.flash-next-hint')
    expect(hint).to_contain_text('正在后台预读镜像')
    drop(loader, 'C:/qa/replacement-loader.bin')
    expect(loader.locator('strong')).to_have_text('replacement-loader.bin')
    call_start = page.evaluate('pageFixture.calls.length')
    page.get_by_role('button', name='下一步：设备连接').click()
    device = page.locator('.vi-device').first
    device.click()
    expect(device.get_by_role('radio')).to_be_checked()
    expect(page.get_by_role('button', name='下一步：确认烧写')).to_have_count(0)
    review = page.get_by_role('region', name='确认烧录')
    expect(review).to_contain_text('slow.img')
    start = page.locator('.v2w-confirm-actions .v2w-primary')
    expect(start).to_be_enabled()
    expect(page.get_by_role('button', name='返回选镜像')).to_be_enabled()
    page.evaluate("pageFixture.usb.push({...pageFixture.usb[0],key:'1:3',port:'3'})")
    page.get_by_role('button', name='重新检测', exact=True).click()
    second = page.locator('.vi-device').nth(1)
    second.click()
    expect(review).to_contain_text('1:3')
    page.locator('#v2-step-2').click()
    expect(page.locator('[data-medium="eMMC"]')).to_have_attribute('aria-pressed', 'true')
    page.locator('#v2-step-1').click()
    maker = page.locator('.maker-grid').get_by_role('button', name='瑞芯微')
    expect(maker).to_have_attribute('aria-pressed', 'true')
    page.locator('#v2-step-2').click()
    expect(page.get_by_role('heading', name='RK3576 · 目标存储')).to_be_visible()
    page.locator('#v2-step-3').click()
    expect(image.locator('strong')).to_have_text('slow.img')
    expect(loader.locator('strong')).to_have_text('replacement-loader.bin')
    page.locator('#v2-step-1').click()
    maker.click()
    page.locator('#v2-step-4').click()
    expect(second.get_by_role('radio')).to_be_checked()
    expect(review).to_contain_text('1:3')
    expect(start).to_be_enabled()
    expect(start).to_be_in_viewport(ratio=1)
    assert device.bounding_box()['y'] < review.bounding_box()['y']
    assert page.evaluate('pageFixture.slowImage.reads') == 1
    calls = page.evaluate('i => pageFixture.calls.slice(i)', call_start)
    assert not {'imager_file_identity', 'imager_inspect_vendor_image', 'workbench_start_flash'}.intersection(calls), calls
    start.click()
    expect(page.get_by_role('dialog', name='确认烧录 eMMC？')).to_be_visible()
    page.evaluate("""() => {
        pageFixture.usb.pop();
        return window.__TAURI_INTERNALS__.invoke('plugin:event|emit', {
          event:'usb-hotplug', payload:{event:'left',port:3,busId:1,vendorId:0x2207,productId:0x350e}
        });
    }""")
    expect(page.get_by_role('dialog')).to_have_count(0)
    expect(review).to_contain_text('1:2')
    expect(start).to_be_enabled()
    start.click()
    page.get_by_role('dialog').get_by_role('button', name='擦除并烧录').click()
    preparation = page.get_by_role('region', name='烧录准备')
    expect(preparation).to_contain_text('正在检查镜像和设备')
    expect(start).to_have_count(0)
    page.evaluate("""() => {
        pageFixture.detached = pageFixture.usb.pop();
        return window.__TAURI_INTERNALS__.invoke('plugin:event|emit', {
          event:'usb-hotplug', payload:{event:'left',port:2,busId:1,vendorId:0x2207,productId:0x350e}
        });
    }""")
    expect(page.locator('.v2w-preflight-error')).to_contain_text('目标 USB 已断开')
    page.evaluate('pageFixture.usb.push(pageFixture.detached)')
    page.locator('.v2w-preflight-error').get_by_role('button', name='重新检测设备').click()
    expect(start).to_be_enabled()
    start.click()
    page.get_by_role('dialog').get_by_role('button', name='擦除并烧录').click()
    expect(preparation).to_contain_text('正在检查镜像和设备')
    page.evaluate("""() => {
        const slow = pageFixture.slowImage;
        slow.finish();
        slow.pending = new Promise(resolve => { slow.finish = resolve });
    }""")
    expect(preparation).to_contain_text('正在复核设备和文件指纹')
    page.wait_for_function('pageFixture.slowImage.reads === 2')
    page.evaluate("""() => {
        pageFixture.unreadableFile = pageFixture.slowImage.path;
        pageFixture.slowImage.finish();
    }""")
    expect(page.locator('body')).to_contain_text('测试文件不可读取')
    assert page.evaluate('pageFixture.slowImage.reads') == 2
    assert 'workbench_start_flash' not in page.evaluate('i => pageFixture.calls.slice(i)', call_start)
    page.evaluate('pageFixture.unreadableFile = null')
    page.locator('#v2-step-3').click()
    expect(hint).to_contain_text('镜像预读完成')
    page.evaluate('delete pageFixture.slowImage')


def test_a1_partitions(page, results):
    page.reload()
    page.get_by_role('navigation', name='工作台导航').get_by_role('button', name='单台烧录').click()
    page.locator('.maker-grid').get_by_role('button', name='瑞芯微').click()
    page.locator('[data-model="RK3576"]').click()
    page.locator('[data-medium="eMMC"]').click()
    page.evaluate("pageFixture.attached=[{vendor:'rockchip',key:'1:2',pid:0x350e,loader:true}]")
    dlg = page.get_by_role('dialog')

    def button(label):
        return dlg.get_by_role('button', name=label, exact=True)

    page.evaluate("pageFixture.attached.push({vendor:'rockchip',key:'1:3',pid:0x350e,loader:false})")
    page.locator('.a1-launch').click()
    expect(dlg.locator('.emmc-port').filter(has_text='USB 1:2')).to_be_disabled()
    page.evaluate('pageFixture.attached.pop()')
    page.evaluate("pageFixture.a1ReadOnly=true;pageFixture.attached.find(d=>d.key==='1:2').loader=false")
    button('重新检测').click()
    dlg.locator('.emmc-port').filter(has_text='USB 1:2').click()
    expect(dlg).to_contain_text('只读连接')
    page.evaluate("pageFixture.nextFile='C:/qa/dshanpi-a1.img.gz'")
    button('选择镜像').click()
    button('备份并预览').click()
    expect(dlg).to_contain_text('只读预览')
    expect(dlg.locator('.a1-confirm')).to_have_count(0)
    expect(button('确认写入')).to_have_count(0)
    page.evaluate("pageFixture.a1ReadOnly=false;pageFixture.attached.find(d=>d.key==='1:2').loader=true")
    button('重新检测').click()
    dlg.locator('.emmc-port').filter(has_text='USB 1:2').click()
    expect(dlg.locator('[data-write=true]')).to_have_count(2)
    expect(dlg.locator('.a1-row').filter(has_text='A1DATA')).to_contain_text('保留')
    dlg.get_by_text('单独备份分区到电脑').click()
    button('备份 p3').click()
    expect(dlg).to_contain_text('C:/qa/p3.bin')
    expect(dlg).to_contain_text('没有写入设备')
    button('重新检测').click()
    dlg.locator('.emmc-port').filter(has_text='USB 1:2').click()
    dlg.get_by_role('button',name='仅启动分区').click()
    expect(dlg.locator('[data-write=true]')).to_have_count(1)
    expect(dlg.locator('[data-write=true]')).to_contain_text('p1')
    page.evaluate("pageFixture.nextFile='C:/qa/dshanpi-a1.img.gz'")
    button('选择镜像').click()
    button('备份并预览').click()
    expect(button('确认写入')).to_be_disabled()
    assert page.evaluate('pageFixture.a1Request.selection') == 'p1'
    dlg.get_by_role('checkbox').check()
    dlg.get_by_role('textbox').fill('A1 1:2')
    expect(button('确认写入')).to_be_enabled()
    button('取消').click()
    expect(dlg).to_have_count(0)
    assert 'imager_a1_execute' not in page.evaluate('pageFixture.calls')
    assert 'imager_emmc_erase' not in page.evaluate('pageFixture.calls')
    results.append('A1 分区多设备拦截、只读握手和预览、分区导出及写入确认隔离')
    page.reload()


def test_pages(page, results, capture):
    def tab(label):
        page.locator('.imager-app-tabs').get_by_role('button', name=label, exact=True).click()

    def ai(label):
        page.locator('.im-ai-rail').get_by_role('button', name=label, exact=True).click()

    def button(label):
        return page.get_by_role('button', name=label, exact=True)

    def settings():
        page.locator('.imager-app-header [aria-label="设置"]').click()
        expect(page.get_by_test_id('settings-language')).to_be_visible()

    def save():
        page.locator('.settings-footer .settings-btn-primary').click()

    # Passive detection, manual override, stand-alone erase and direct SD write.
    page.evaluate("pageFixture.attached=[{vendor:'rockchip',key:'1:2',pid:0x350e,loader:true}]")
    expect(button('瑞芯微')).to_have_attribute('aria-pressed','true')
    button('全志').click()
    page.wait_for_timeout(2100)
    expect(button('全志')).to_have_attribute('aria-pressed','true')
    button('瑞芯微').click()
    page.locator('[data-model="RK3576"]').click()
    page.locator('[data-medium="eMMC"]').click()
    dlg=page.get_by_role('dialog')
    page.evaluate("pageFixture.attached.push({vendor:'rockchip',key:'1:3',pid:0x350e,loader:false})")
    button('擦除 eMMC…').click()
    expect(dlg.locator('.emmc-port').filter(has_text='USB 1:3')).to_be_disabled()
    capture('emmc-erase-devices')
    port=dlg.locator('.emmc-port').filter(has_text='USB 1:2')
    port.click()
    expect(dlg).to_contain_text('8,589,934,592')
    dlg.get_by_role('button',name='更换设备').click()
    port.click()
    dlg.get_by_role('button',name='取消').click()
    expect(dlg).to_have_count(0)
    assert 'imager_emmc_cancel' in page.evaluate('pageFixture.calls')
    button('擦除 eMMC…').click()
    port.click()
    expect(dlg.locator('.emmc-device')).to_contain_text('USB 1:2')
    capture('emmc-erase-confirm')
    rect=dlg.bounding_box()
    viewport=page.viewport_size
    for position,size in [('x','width'),('y','height')]:
        assert abs(rect[position]*2+rect[size]-viewport[size])<3, rect
    assert 'imager_emmc_erase' not in page.evaluate('pageFixture.calls')
    page.evaluate('pageFixture.holdErase=true')
    dlg.get_by_role('button',name='确认擦除').click()
    expect(dlg.get_by_role('progressbar')).to_be_visible()
    page.keyboard.press('Escape')
    expect(dlg.get_by_role('button',name='关闭')).to_be_disabled()
    page.evaluate('pageFixture.finishErase()')
    expect(dlg).to_contain_text('擦除完成')
    capture('emmc-erase-done')
    dlg.get_by_role('button',name='关闭').click()
    page.evaluate('pageFixture.holdErase=false; pageFixture.failErase=true')
    button('擦除 eMMC…').click()
    port.click()
    dlg.get_by_role('button',name='确认擦除').click()
    expect(dlg.get_by_role('alert')).to_contain_text('连接中断')
    dlg.get_by_role('button',name='重新检测').click()
    expect(port).to_be_visible()
    dlg.get_by_role('button',name='关闭').click()
    page.evaluate('pageFixture.attached.pop(); pageFixture.failErase=false')
    page.locator('[data-medium="SD"]').click()
    page.locator('.v2-foot-actions .v2-primary').click()
    page.evaluate("pageFixture.nextFile='C:/qa/card.img.xz'")
    button('选择镜像').click()
    expect(page.locator('.card-image-slot')).to_contain_text('card.img.xz')
    expect(page.locator('.v2-status-facts')).to_contain_text('电脑读卡器')
    button('上一步').click()
    expect(page.locator('[data-medium="SD"]')).to_have_attribute('aria-pressed','true')
    page.locator('.v2-foot-actions .v2-primary').click()
    expect(page.locator('.card-image-slot')).to_contain_text('card.img.xz')
    capture('reader-image')
    button('下一步：选择读卡器').click()
    page.locator('.reader-row input').check()
    capture('reader-selected')
    button('下一步：确认写卡').click()
    page.evaluate('pageFixture.readerDisconnected=true')
    page.locator('#v2-step-3').click()
    expect(page.locator('.reader-empty')).to_contain_text('未发现可写')
    expect(button('下一步：确认写卡')).to_be_disabled()
    page.evaluate('pageFixture.readerScanError=true')
    button('重新检测').click()
    expect(page.locator('.reader-empty')).to_contain_text('存储服务不可用')
    page.evaluate('pageFixture.readerScanError=false; pageFixture.readerDisconnected=false')
    button('重新检测').click()
    expect(page.locator('.reader-row input')).not_to_be_checked()
    page.locator('.reader-row input').check()
    button('下一步：确认写卡').click()
    capture('reader-before-write')
    expect(page.locator('.card-destination')).to_contain_text('QA Reader')
    assert 'imager_card_write' not in page.evaluate('pageFixture.calls')
    page.evaluate('pageFixture.holdCardWrite=true; pageFixture.failCardWrite=true')
    button('擦写所选卡').click()
    expect(page.locator('.card-writer h2')).to_have_text('正在写卡与校验')
    expect(button('上一步')).to_be_disabled()
    expect(button('擦写所选卡')).to_be_disabled()
    capture('reader-writing')
    page.evaluate('pageFixture.finishCardWrite()')
    expect(page.locator('.card-writer [role="alert"]')).to_contain_text('连接中断')
    expect(button('擦写所选卡')).to_have_count(0)
    expect(page.locator('.card-writer')).not_to_contain_text('SHA-256 与源镜像一致')
    capture('reader-failed')
    page.evaluate("pageFixture.readerName='USB-SD-Reader-'+'very-long-device-name-'.repeat(12)")
    button('重新检测存储卡').click()
    expect(page.locator('.reader-row input')).not_to_be_checked()
    expect(button('下一步：确认写卡')).to_be_disabled()
    expect(page.locator('.reader-row strong')).to_contain_text('very-long-device-name-')
    capture('reader-long-name')
    page.evaluate('pageFixture.holdCardWrite=false; pageFixture.failCardWrite=false; pageFixture.readerName=null')
    button('重新检测').click()
    page.locator('.reader-row input').check()
    button('下一步：确认写卡').click()
    button('擦写所选卡').click()
    expect(page.locator('.card-writer')).to_contain_text('已回读写入范围')
    capture('reader-verified')
    navigation = page.get_by_role('navigation', name='工作台导航')
    navigation.get_by_role('button', name='端口管理', exact=True).click()
    expect(page.get_by_role('region', name=re.compile(r'^烧录端口'))).to_contain_text('qa-usb-reader')
    navigation.get_by_role('button', name='单台烧录', exact=True).click()
    page.locator('#v2-step-1').click()
    page.evaluate("pageFixture.attached=[]")
    results.append('只读厂商识别、手动切换、RK Loader 独立擦除和 TF 读卡器写后校验（模拟 IPC）')
    test_emmc_families(page, results, capture)
    test_target_matrix(page, results)
    # Reproduce the RC3 picker path without entering an EVB or board alias.
    next_step = page.locator('.v2-foot-actions .v2-primary, #v2-confirm-flash')
    page.locator('.target-vendors').get_by_role('button', name='瑞芯微').click()
    page.locator('.target-families').get_by_role('button', name='RK35 系列').click()
    page.locator('[data-model="RK3576"]').click()
    expect(next_step).to_be_disabled()
    for medium in ('SPI NOR', 'SPI NAND'):
        expect(page.locator(f'[data-medium="{medium}"]')).to_be_disabled()
    page.locator('[data-medium="eMMC"]').click()
    expect(page.get_by_role('combobox', name='具体板型', exact=True)).to_have_value('')
    expect(next_step).to_be_enabled()
    capture('rk3576-emmc-ready')
    next_step.click()
    expect(page.locator('.v2-basic')).to_have_attribute('data-step', '2')
    expect(next_step).to_be_disabled()
    page.locator('.vendor-switch').get_by_role('button', name='主线 eMMC 整盘').click()
    page.evaluate("pageFixture.nextFile='C:/qa/disk.img'")
    button('选择文件').click()
    expect(next_step).to_be_disabled()
    page.evaluate("pageFixture.nextFile=pageFixture.unreadableFile='C:/qa/missing-loader.bin'")
    page.get_by_role('button', name='选择 Loader').click()
    expect(page.get_by_role('alert')).to_contain_text('Loader 读取失败')
    expect(next_step).to_be_enabled()  # File checks continue on the device connection step.
    page.evaluate("pageFixture.nextFile='C:/qa/loader.bin'")
    page.get_by_role('button', name='更换 Loader').click()
    expect(next_step).to_be_enabled()
    test_rk_file_drops(page)
    expect(next_step).to_be_enabled()
    page.locator('.vendor-switch').get_by_role('button', name='厂商 update.img').click()
    page.evaluate("pageFixture.nextFile='C:/qa/rockchip-update.img'")
    button('选择文件').click()
    expect(next_step).to_be_enabled()
    page.evaluate("""() => {
        const invoke = window.__TAURI_INTERNALS__.invoke;
        pageFixture.failUsbWatch = true;
        window.__TAURI_INTERNALS__.invoke = (cmd,args,...rest) => {
            if (pageFixture.failUsbWatch && cmd === 'plugin:event|listen' && args.event === 'usb-hotplug')
                return Promise.reject('QA hotplug unavailable');
            return invoke(cmd,args,...rest);
        };
        pageFixture.usb=[{key:'1:2',flasherKind:'openrockcli',vid:0x2207,pid:0x3576,bus:1,
                          port:'2',mode:'loader',chip:'RK3576',dfuAlternates:[]}];
    }""")
    next_step.click()
    expect(page.locator('.v2-basic')).to_have_attribute('data-step', '3')
    page.locator('.vi-device').click()
    alert = page.get_by_role('alert').filter(has_text='无法监听设备连接变化')
    expect(alert).to_be_visible()
    expect(next_step).to_be_disabled()
    page.evaluate('pageFixture.failUsbWatch=false')
    alert.get_by_role('button', name='重新检测设备').click()
    page.locator('.vi-device').click()
    expect(next_step).to_be_enabled()
    results.append('USB 监听失败后选择设备仍显示原因；重新检测可恢复预检')
    results.append('RK3576：板型留空，选择 eMMC 后进入选镜像；主线整盘需要 Loader，厂商包可进入设备连接')
    page.reload()

    # Select actual model and medium for each vendor and return through the wizard.
    for vendor,family,model,medium in [
            ('全志','F','F101','SPI NOR'),('瑞芯微','RK35','RK3588','eMMC'),
            ('恩智浦','i.MX','i.MX8','eMMC'),('意法半导体','STM32MP','STM32MP1','eMMC'),
            ('嘉楠','Kendryte','K230','SD')]:
        page.locator('.target-vendors').get_by_role('button',name=vendor).click()
        page.locator('.target-families').get_by_role('button',name=family+' 系列').click()
        page.locator(f'[data-model="{model}"]').click()
        page.locator(f'[data-medium="{medium}"]').click()
        capture('target-'+model)
        choose=page.locator('.v2c-select-model input,.v2c-select-model select')
        if choose.count():
            if choose.evaluate("e=>e.tagName")== 'SELECT':
                choose.select_option(index=1)
            else:
                choose.fill('QA test board')
        page.locator('.v2-foot-actions .v2-primary').click()
        expect(page.locator('.v2-basic')).to_have_attribute('data-step','2')
        capture('system-'+model)
        sources=['最近使用','本地文件']
        if model=='F101':
            expect(page.locator('input[value="vendor"]')).to_be_checked()
            page.locator('input[value="mainline_spinor"]').check()
            sources.insert(0,'板型资源')
        for source in sources:
            page.locator('.v2c-tabs').get_by_role('button',name=source).click()
            expect(page.locator('.v2-foot-actions .v2-primary')).to_be_disabled()
        if model=='F101':
            page.locator('input[name="aw-system-route"][value="mainline_spinor"]').check()
            page.evaluate("pageFixture.nextFile='C:/qa/zephyr.bin'")
            button('选择镜像…').click()
            expect(page.get_by_role('alert')).to_contain_text('文件开头缺少 eGON.BT0')
            expect(page.get_by_text('必选 · 请选择含 FES 和 U-Boot 的板卡配套引导包。')).to_be_visible()
            expect(page.get_by_text('连续写入 SPI NOR',exact=False)).to_have_count(0)
            expect(page.locator('.v2-foot-actions .v2-primary')).to_be_disabled()
            assemble=button('选择启动来源并合成…')
            page.evaluate('pageFixture.nextFile=null')
            assemble.click()
            expect(assemble).to_be_enabled()
            page.evaluate("pageFixture.nextFile='C:/qa/loader.img'")
            assemble.click()
            expect(page.get_by_text('未找到此 F101 XIP 配置的启动段。')).to_be_visible()
            expect(page.locator('.v2-foot-actions .v2-primary')).to_be_disabled()
            page.evaluate("pageFixture.nextFile='C:/qa/xip-boot_spi.bin'")
            assemble.click()
            expect(page.locator('.imager-image-line').first).to_contain_text('system.img')
            expect(page.locator('.v2-foot-actions .v2-primary')).to_be_disabled()
            for name, action in [('loader.img','选择引导包…'),
                                 ('BUILD-INFO.json','选择参考清单…')]:
                page.evaluate('file => pageFixture.nextFile=file','C:/qa/'+name)
                button(action).click()
                if name == 'loader.img':
                    expect(page.locator('.v2-foot-actions .v2-primary')).to_be_enabled()
                    assert page.evaluate('pageFixture.lastDialog.defaultPath') == 'C:/qa/'
            for trigger, panel in [('分析系统镜像','image'),('检查引导组件','loader')]:
                button(trigger).click()
                inspector=page.locator('.imager-review-page')
                expect(inspector).to_have_attribute('data-inspector',panel)
                expect(inspector.locator('h2')).to_be_focused()
                if panel=='loader':
                    expect(inspector).to_contain_text('fes1.fex')
                else:
                    expect(inspector).to_contain_text('启动与预留区')
                capture('f101-'+panel)
                page.keyboard.press('Escape')
                expect(button(trigger)).to_be_focused()
            expect(page.locator('.imager-image-review input[type=checkbox]')).to_have_count(0)
            expect(page.locator('.v2-foot-actions .v2-primary')).to_be_enabled()
            page.locator('.v2c-tabs').get_by_role('button',name='最近使用').click()
            expect(page.locator('.v2-foot-actions .v2-primary')).to_be_disabled()
            page.locator('.v2c-tabs').get_by_role('button',name='本地文件').click()
            expect(button('更换参考清单…')).to_be_visible()
            expect(page.locator('.v2-foot-actions .v2-primary')).to_be_enabled()
            page.locator('input[name="aw-system-route"][value="vendor"]').check()
            expect(button('选择镜像…')).to_be_visible()
            expect(page.locator('.v2-foot-actions .v2-primary')).to_be_disabled()
            page.locator('input[name="aw-system-route"][value="mainline_spinor"]').check()
            expect(page.locator('.v2-foot-actions .v2-primary')).to_be_enabled()
            page.locator('.v2c-tabs').get_by_role('button',name='最近使用').click()
            page.locator('.v2c-recent-row').filter(has_text='system.img').click()
            expect(page.locator('.image-desk-loader,.imager-image-line').filter(has_text='loader.img')).to_be_visible()
            expect(page.locator('.v2-foot-actions .v2-primary')).to_be_enabled()
            results.append('F101 厂商与主线路线独立恢复；手动点最近镜像同时恢复并复核该条目的 RAM Loader')
            page.reload()
            page.locator('.target-vendors').get_by_role('button',name=vendor).click()
            page.locator('.target-families').get_by_role('button',name=family+' 系列').click()
            page.locator('[data-model="F101"]').click()
            page.locator('[data-medium="SPI NOR"]').click()
            page.locator('.v2-foot-actions .v2-primary').click()
            expect(page.locator('input[value="vendor"]')).to_be_checked()
            page.locator('input[value="mainline_spinor"]').check()
            expect(page.locator('body')).to_contain_text('system.img')
            expect(page.locator('body')).to_contain_text('loader.img')
            expect(page.locator('.v2-foot-actions .v2-primary')).to_be_enabled()
            assert 'plugin:dialog|open' not in page.evaluate('pageFixture.calls')
            page.evaluate("""pageFixture.usb=[3,4].map(port=>({
               key:'location:pciroot(0)#pci(1400)#usbroot(0)#usb(9)#usb('+port+')',
               flasherKind:'openixcli',vid:0x1f3a,pid:0xefe8,bus:1,port:'9.'+port,
               mode:'fel/fes',chip:'Allwinner',dfuAlternates:[]}))""")
            page.locator('.v2-foot-actions .v2-primary').click()
            rows=page.locator('.vi-device')
            expect(rows).to_have_count(2)
            expect(rows.first.get_by_role('radio')).to_be_checked()
            if page.evaluate("navigator.userAgent.includes('Windows')"):
                driver_help = page.locator('.vi-bar').get_by_role('button',name='安装驱动')
                driver_help.click()
                panel = page.get_by_role('region',name='下载口驱动安装')
                expect(panel).to_contain_text('1f3a:efe8')
                expect(panel).not_to_contain_text('Zadig')
                panel.get_by_role('button',name='安装全志 FEL 驱动').click()
                expect(page.locator('body')).to_contain_text('已确认全志 FEL 设备正在使用 usbUDisc 驱动。')
                capture('windows-fel-driver')
                results.append('全志设备连接页调用 FEL 驱动安装并显示设备绑定结果（模拟 IPC）')
            for i in (1,0):
                rows.nth(i).click()
                expect(rows.nth(i).get_by_role('radio')).to_be_checked()
                expect(page.locator('.vi-device input:checked')).to_have_count(1)
                expect(page.locator('#v2-confirm-flash')).to_be_enabled()
                expect(page.locator('.r3-connect-facts')).to_contain_text('USB 端口 9.'+str(i+3))
            expect(page.locator('.vi-port-path code')).to_be_hidden()
            capture('windows-f101-selected')
            page.locator('.vi-bar').get_by_role('button',name='重新检测').click()
            expect(rows.first.get_by_role('radio')).to_be_checked()
            expect(page.locator('#v2-confirm-flash')).to_be_enabled()
            assert 'workbench_save_device' not in page.evaluate('pageFixture.calls')
            page.get_by_role('button',name='返回选镜像').click()
            results.append('F101 两个同型号 USB 设备按端口单选，重检后保留所选端口')
            results.append('F101 仅选文件时持续默认厂商包；切回主线后恢复对应镜像与 RAM Loader')
            results.append('F101 主线 SPI NOR：镜像分析、清单布局、RAM FES 组件及返回焦点')
        else:
            routes=page.locator('.vendor-switch button')
            expect(routes).to_have_count(2)
            for i in (1,0):
                routes.nth(i).click()
                expect(page.locator('.v2-foot-actions .v2-primary')).to_be_disabled()
                capture(model+'-route-'+str(i+1))
            if model == 'STM32MP1':
                page.evaluate("pageFixture.fileAlternates=[0,2]; pageFixture.nextFile='C:/qa/multi.dfu'")
                button('选择文件').click()
                expect(page.get_by_role('alert')).to_contain_text('一个明确的 DFU Alternate')
                expect(next_step).to_be_disabled()
                page.evaluate("pageFixture.fileAlternates=[2]; pageFixture.nextFile='C:/qa/single.dfu'")
                button('更换文件').click()
                expect(next_step).to_be_enabled()
                page.evaluate("""pageFixture.usb=[{key:'1:3',flasherKind:'dfu-util',vid:0x0483,pid:0xdf11,
                    bus:1,port:'3',mode:'dfu',chip:'STM32MP1',dfuAlternates:[
                    {number:0,name:'boot'},{number:2,name:'root'}]}]""")
                next_step.click()
                page.locator('.vi-device').click()
                alternate = page.locator('.vendor-field select')
                alternate.select_option('0')
                expect(page.get_by_role('status').filter(has_text='与容器内目标不一致')).to_be_visible()
                expect(next_step).to_be_disabled()
                alternate.select_option('2')
                expect(next_step).to_be_enabled()
                page.locator('#v2-step-2').click()
                results.append('STM32 多目标镜像及接口不匹配均显示原因，更换镜像并选对接口后恢复')
            if model == 'i.MX8':
                routes.nth(1).click()
                page.evaluate("""pageFixture.nextFile='C:/qa/disk.wic';
                    pageFixture.usb=[{key:'1:3',flasherKind:'uuu',vid:0x1fc9,pid:1,bus:1,
                    port:'3',mode:'sdp',chip:'i.MX8',dfuAlternates:[]}]""")
                button('选择文件').click()
                next_step.click()
                page.locator('.vi-device').click()
                expect(next_step).to_be_disabled()
                expect(page.get_by_role('status').filter(has_text='UUU 内置 -b 配方')).to_be_visible()
                page.locator('#v2-step-2').click()
                routes.nth(0).click()
                page.evaluate("pageFixture.nextFile='C:/qa/flash.uuu'")
                button('选择文件').click()
                next_step.click()
                page.locator('.vi-device').click()
                expect(next_step).to_be_enabled()
                page.locator('#v2-step-2').click()
                results.append('NXP 缺保存配方时提示所需参数，改用独立 UUU 脚本可以预检')
        page.locator('.v2-foot-actions').get_by_role('button',name='上一步',exact=False).click()
        results.append(vendor+'：目标、介质、'+'、'.join(sources)+'与返回')

    test_write(page, 'success', results, capture)
    page.reload()
    test_write(page, 'failed', results, capture)
    page.reload()
    page.evaluate("window.pageFixture.calls=[]")
    settings()
    page.get_by_test_id('settings-theme-mode').select_option('dark')
    expect(page.locator('.imager-themed')).to_have_attribute('data-theme','dark')
    page.keyboard.press('Escape')
    expect(page.locator('.imager-themed')).to_have_attribute('data-theme','light')
    expect(page.locator('.imager-app-header [aria-label="设置"]')).to_be_focused()
    settings()
    page.get_by_test_id('settings-theme-mode').select_option('dark')
    page.evaluate("window.pageFixture.calls=[]")
    save()
    expect(page.get_by_test_id('settings-save-success')).to_be_visible()
    assert not set(page.evaluate('pageFixture.calls')) & {
        'cloud_sync_set_enabled','diagnostics_set_enabled','efex_set_usb_backend'}
    page.get_by_test_id('settings-close').click()
    page.reload()
    settings()
    expect(page.get_by_test_id('settings-theme-mode')).to_have_value('dark')
    page.get_by_test_id('settings-theme-mode').select_option('light')
    backend=page.get_by_role('combobox',name='USB 驱动',exact=True)
    original=backend.input_value()
    available=backend.locator('option').evaluate_all('(options)=>options.map(o=>o.value)')
    changed=next((value for value in available if value != original),original)
    backend.select_option(changed)
    page.evaluate('pageFixture.backendChanges=[]')
    page.evaluate('pageFixture.failSettings=true')
    save()
    expect(page.get_by_test_id('settings-save-error')).to_contain_text('test settings write failed')
    assert page.evaluate('pageFixture.backendChanges')==([changed,original] if changed != original else [])
    page.evaluate('pageFixture.failSettings=false')
    page.evaluate('pageFixture.holdSave=true')
    save()
    expect(page.get_by_test_id('settings-close')).to_be_disabled()
    page.keyboard.press('Escape')
    expect(page.locator('.settings-content')).to_have_attribute('aria-busy','true')
    page.wait_for_function("typeof pageFixture.finishSave==='function'")
    page.evaluate('() => {pageFixture.holdSave=false;pageFixture.finishSave()}')
    expect(page.get_by_test_id('settings-save-success')).to_be_visible()
    page.get_by_test_id('settings-close').click()
    page.evaluate('pageFixture.failDiagnostics=true')
    settings()
    save()
    expect(page.get_by_test_id('settings-save-success')).to_be_visible()
    button('检查更新').click()
    expect(page.get_by_text('已是最新版本',exact=True)).to_be_visible()
    page.evaluate('pageFixture.updateError=true')
    button('检查更新').click()
    expect(page.locator('.settings-update-error')).to_contain_text('QA update offline')
    page.evaluate("""() => {
        pageFixture.updateError=false;
        pageFixture.update={rid:8,version:'9.0.0-test',body:'QA notes',rawJson:{strategy:'full'}};
    }""")
    button('检查更新').click()
    expect(page.locator('.settings-update-available')).to_contain_text('9.0.0-test')
    button('跳过此版本').click()
    button('检查更新').click()
    expect(button('跳过此版本')).to_be_disabled()
    page.evaluate("pageFixture.update.version='9.0.1-test'")
    button('检查更新').click()
    expect(button('跳过此版本')).to_be_enabled()
    capture('settings-update')
    page.get_by_test_id('settings-close').click()
    results.append('设置：预览、Esc 撤销与焦点、保存、重启恢复、写失败重试、诊断离线')
    results.append('软件更新：最新、离线、新版说明、跳过当前版本、发现更高版本')

    page.evaluate("""pageFixture.tasks=['completed','succeeded','failed'].map((status,i)=>({
        taskId:'qa-'+i,deviceId:1,kind:'test',startedAt:100+i,status,phase:'fixture'}))""")
    page.locator('.imager-app-header [aria-label="任务记录"]').click()
    dialog=page.locator('.imager-records')
    expect(dialog.locator('tbody tr')).to_have_count(3)
    result=dialog.get_by_label('结果')
    expect(result.locator('option')).to_have_count(3)
    result.select_option(label='完成')
    expect(dialog.locator('tbody tr')).to_have_count(2)
    dialog.locator('tbody tr').last.get_by_role('button').click()
    expect(dialog.locator('section code').first).to_have_text('qa-1')
    capture('task-records')
    page.evaluate("pageFixture.tasks=pageFixture.tasks.filter(row=>row.status==='failed')")
    dialog.get_by_role('button',name='刷新').click()
    expect(result).to_have_value('')
    expect(dialog.locator('tbody tr')).to_have_count(1)
    page.evaluate('pageFixture.failRecords=true')
    dialog.get_by_role('button',name='刷新').click()
    expect(dialog.get_by_role('alert')).to_be_visible()
    expect(dialog.get_by_role('button',name='导出选中记录')).to_be_disabled()
    page.evaluate('pageFixture.failRecords=false')
    dialog.get_by_role('button',name='刷新').click()
    expect(dialog.get_by_role('button',name='导出选中记录')).to_be_enabled()
    dialog.get_by_role('button',name='导出选中记录').click()
    page.wait_for_function("pageFixture.exported?.task?.taskId==='qa-2'")
    assert page.evaluate("pageFixture.exported.steps[0].stepName")=='qa-2'
    page.keyboard.press('Escape')
    results.append('任务记录：筛选、详情、刷新后选项失效、错误恢复、导出门禁')

    tab('高级功能')
    expect(page.get_by_label('搜索单板')).to_be_visible()
    button('添加设备').click()
    expect(page.get_by_test_id('linux-settings-dialog')).to_be_visible()
    capture('device-new')
    page.get_by_test_id('linux-settings-dialog').get_by_role('button',name='关闭',exact=True).click()
    page.evaluate('board => sessionStorage.qaBoard=JSON.stringify(board)',
                  dict(offline_board_fields(), id=7, boardUid='qa-offline', serialPort='COM77'))
    page.reload()
    tab('高级功能')
    page.locator('.board-item-select').get_by_text('QA-OFFLINE-F101').click()
    page.get_by_test_id('linux-tab-overview').click()
    files=page.get_by_test_id('adb-file-transfer')
    for action in ('发送文件至设备','从设备接收','刷新目录'):
        expect(files.get_by_role('button',name=action,exact=True)).to_be_disabled()
    capture('device-overview')
    page.get_by_test_id('linux-tab-serial').click()
    expect(page.locator('.device-console-view').get_by_role('button',name='粘贴')).to_be_disabled()
    serial = page.locator('.device-console-view')
    expect(serial.get_by_role('button',name='连接串口')).to_be_enabled()
    # Cover the old automatic three-second reclaim loop.
    page.wait_for_timeout(3300)
    background = set(page.evaluate('pageFixture.calls'))
    assert not background.intersection({'serial_wait_and_open','ch347_list_devices',
        'workbench_scan_flasher_devices','gateway_start','workbench_start_tunnel'}), background
    serial.get_by_role('button',name='连接串口').click()
    expect(serial.get_by_role('button',name='断开串口')).to_be_enabled()
    assert page.evaluate('pageFixture.openPort') == 'COM77'
    serial.get_by_role('button',name='断开串口').click()
    expect(serial.get_by_role('button',name='连接串口')).to_be_enabled()
    page.wait_for_timeout(3300)
    assert page.evaluate("!pageFixture.openPort && pageFixture.calls.filter(x=>x==='serial_wait_and_open').length===1")
    results.append('浏览高级功能和串口页保持空闲；显式连接、断开后不再抢占端口')
    capture('device-serial')
    page.get_by_test_id('linux-tab-sdk').click()
    expect(page.get_by_test_id('linux-sdk-terminal').get_by_role('button',name='新建终端')).to_be_disabled()
    capture('device-ssh')
    page.get_by_test_id('linux-tab-flash').click()
    expect(page.locator('.lynx-device-tool-content').get_by_role('button',name='确认写入…')).to_be_disabled()
    capture('device-flash')
    page.get_by_test_id('linux-header-device-settings').click()
    expect(page.get_by_test_id('linux-board-name')).to_have_value('QA-OFFLINE-F101')
    page.get_by_test_id('linux-settings-dialog').get_by_role('button',name='关闭',exact=True).click()
    results.append('高级功能：设备列表、概览、ADB、串口、SSH、固件烧录离线状态及设备设置')

    page.evaluate("""() => {
      pageFixture.projects=[{id:3,deviceId:7,name:'QA SDK',mcpServerName:'qa-sdk',hostId:1,
        localGatewayPort:8770,remoteForwardPort:25756,sdkDir:'/sdk',aiProvider:'codex'}];
      pageFixture.channel={projectId:3,deviceId:7,running:true,verified:true,
         port:8770,endpoint:'http://127.0.0.1:8770/mcp'};
      pageFixture.tunnels=[{projectId:3,state:'connected',localPort:8770,remotePort:25756}];
    }""")
    tab('连接 AI')
    for label,title in [('本机 MCP','本机 MCP 通道'),('远端 SDK','远端 SDK 通道'),
                        ('请求确认','请求确认'),('通知','通知')]:
        ai(label)
        expect(page.locator('.im-ai-body h1')).to_have_text(title)
        if label=='本机 MCP':
            expect(button('复制地址')).to_be_enabled()
            expect(page.locator('.im-ai-body')).to_contain_text('http://127.0.0.1:8770/mcp')
            page.evaluate('pageFixture.channel.deviceId=99')
            button('检查服务').click()
            expect(button('复制地址')).to_be_disabled()
        if label=='远端 SDK':
            expect(button('复制远端地址')).to_be_enabled()
            expect(page.locator('.im-ai-body')).to_contain_text('http://127.0.0.1:25756/mcp')
            expect(button('复制本机地址')).to_be_disabled()
        capture('ai-'+label)
    expect(button('保存通知设置')).to_be_disabled()
    ai('AI 服务')
    name=page.get_by_label('连接名称',exact=True)
    name.fill('QA service')
    page.get_by_label('Base URL').fill('http://127.0.0.1:1/?wrong=1')
    button('保存连接').click()
    expect(page.locator('.im-ai-body')).to_contain_text('Base URL 应为服务地址')
    page.get_by_label('Base URL').fill('http://127.0.0.1:1')
    button('保存连接').click()
    button('测试连接').click()
    expect(page.locator('.im-ai-body')).to_contain_text('连接测试通过')
    capture('ai-provider')
    ai('策略与安全')
    page.get_by_label('策略名称').fill('QA policy')
    button('保存策略与权限').click()
    expect(page.locator('.im-ai-body')).to_contain_text('策略与动作权限已保存')
    capture('ai-policy')
    ai('通知')
    page.get_by_label('发送方式').select_option('none')
    button('保存通知设置').click()
    expect(page.locator('.im-ai-body')).to_contain_text('通知设置已保存')
    ai('AI 服务')
    expect(name).to_have_value('QA service')
    ai('通知')
    expect(page.get_by_label('发送方式')).to_have_value('none')
    page.evaluate("""() => {
        pageFixture.runs=[{id:'qa-run',boardId:'linux:7',taskId:'qa-task',policyId:1,status:'waiting_approval'}];
        pageFixture.rounds=[{id:1,runId:'qa-run',roundIndex:1,createdAt:100,redactedContext:{},
            decision:{decision:'collect_logs',parameters:{}},policyResult:'approval_required',actionResult:'not_executed'}];
    }""")
    ai('请求确认')
    approve=button('允许本次动作')
    expect(approve).to_be_disabled()
    page.locator('.im-ai-check input').check()
    expect(approve).to_be_enabled()
    page.evaluate("pageFixture.rounds[0].id=2")
    approve.click()
    expect(page.locator('.im-ai-body')).to_contain_text('请求已更新')
    expect(approve).to_be_disabled()
    button('拒绝请求并终止监督').click()
    expect(page.locator('.im-ai-body')).to_contain_text('当前设备没有需要确认的请求')
    assert 'supervisor_execute_action' not in page.evaluate('pageFixture.calls')
    results.append('AI 请求确认：核对前禁用、回合变化撤销授权、拒绝测试请求')
    results.append('高级功能新建与取消，AI 六页、服务地址校验、连接测试、策略与通知保存重开')
    tab('烧录系统')
    expect(page.locator('.v2-basic')).to_be_visible()
    results.append('跨工作区返回')


if __name__=='__main__':
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument('dist',type=Path)
    cli.add_argument('output',type=Path)
    cli.add_argument('--executable')
    cli.add_argument('--width',type=int,default=1280)
    cli.add_argument('--height',type=int,default=768)
    cli.add_argument('--platform',choices=['macos','windows'],default='macos')
    cli.add_argument('--theme-screens',action='store_true')
    cli.add_argument('--a1-only', action='store_true', help='Run the offline A1 partition and MCP UI checks')
    cli.add_argument('--serial-only', action='store_true', help='Run offline serial permissions and board binding UI checks')
    args=cli.parse_args()
    tests=Path(__file__).resolve().parent
    mocks=(tests.parents[1]/'node_modules/@tauri-apps/api/mocks.js').read_text(encoding='utf8').split('export {')[0]
    fixtures=(tests/'page-fixtures.js').read_text(encoding='utf8')
    report={'runtime':'Chromium, in-memory IPC','platform':args.platform,'width':args.width,
            'height':args.height,'checks':[], 'pageErrors':[],'screens':[], 'geometry':[]}
    args.output.mkdir(parents=True,exist_ok=True)
    with ThreadingHTTPServer(('127.0.0.1',0),partial(SimpleHTTPRequestHandler,directory=args.dist)) as server, sync_playwright() as pw:
        Thread(target=server.serve_forever,daemon=True).start()
        url=f'http://127.0.0.1:{server.server_port}'
        browser=pw.chromium.launch(headless=True,executable_path=args.executable)
        agent=('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)' if args.platform=='macos'
               else 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)')
        page=browser.new_page(locale='zh-CN',user_agent=agent,
                              viewport={'width':args.width,'height':args.height})
        page.set_default_timeout(6000)
        page.add_init_script(script='(()=>{'+mocks+'\n'+fixtures+'})()')
        page.on('pageerror',lambda e:report['pageErrors'].append(str(e)))
        page.on('dialog',lambda d:d.dismiss())
        page.route('**/*',lambda route:route.continue_() if route.request.url.startswith(url+'/') else route.abort())
        def capture(name):
            expect(page.locator('.target-picker img, .vendor-context img, .v2w-board img, .v2c-chip-package')).to_have_count(0)
            if name in report['screens']:
                return
            overflow=page.evaluate('document.documentElement.scrollWidth - document.documentElement.clientWidth')
            assert overflow <= 1, (name, 'horizontal overflow', overflow)
            geometry=page.evaluate('''() => {
                const brand=document.querySelector('.imager-brand strong');
                const rect=brand.getBoundingClientRect();
                const header=document.querySelector('.imager-app-header').getBoundingClientRect();
                const actions=[...document.querySelectorAll('.v2-foot-actions button,.v2w-confirm-actions button,.card-writer footer button,dialog[open] footer button')]
                    .filter(e=>e.getClientRects().length).map(e=>{
                      const r=e.getBoundingClientRect();
                      return {text:e.textContent.trim(),x:r.x,y:r.y,right:r.right,bottom:r.bottom};
                    });
                const rail=[...document.querySelectorAll('.v2-rail,.board-list,.im-ai-rail')].find(e=>e.getClientRects().length);
                return {brandHeight:rect.height,headerHeight:header.height,railWidth:rail?.getBoundingClientRect().width,actions};
            }''')
            for action in geometry['actions']:
                assert action['x'] >= -1 and action['right'] <= args.width+1, (name,action)
                assert action['y'] >= 0 and action['bottom'] <= args.height+1, (name,action)
            report['geometry'].append({'page':name,**geometry})
            folder=args.output/'screens'
            folder.mkdir(exist_ok=True)
            page.screenshot(path=folder/(name+'.png'),animations='disabled')
            if name.startswith('emmc-erase-'):
                page.get_by_role('dialog').screenshot(path=folder/(name+'-detail.png'),animations='disabled')
            if args.theme_screens:
                themes=page.evaluate('''() => [...document.querySelectorAll('[data-theme]')].map(e=>{
                    const theme=e.dataset.theme;
                    e.dataset.theme=theme==='lynx-light'?'lynx-dark':theme==='light'?'dark':theme;
                    return theme;
                })''')
                page.screenshot(path=folder/(name+'-dark.png'),animations='disabled')
                page.evaluate('themes => [...document.querySelectorAll("[data-theme]")].forEach((e,i)=>e.dataset.theme=themes[i])',themes)
            report['screens'].append(name)
        try:
            page.goto(url)
            test_first_launch(page, report['checks'])
            if args.serial_only:
                test_shared_flash_port(page, report['checks'])
                test_serial_binding(page, report['checks'])
                test_multiple_debug_boards(page, report['checks'])
                assert not report['pageErrors'], report['pageErrors']
                report['passed'] = True
                raise SystemExit(0)
            if args.a1_only:
                test_mcp_service(page, report['checks'])
                test_a1_partitions(page, report['checks'])
                assert not report['pageErrors'], report['pageErrors']
                report['passed'] = True
                raise SystemExit(0)
            test_settings_help(page, report['checks'])
            test_settings_maintenance(page, report['checks'])
            test_online_ports(page, report['checks'])
            test_shared_flash_port(page, report['checks'])
            test_serial_binding(page, report['checks'])
            test_port_power(page, report['checks'])
            test_multiple_debug_boards(page, report['checks'])
            test_chip_wall(page, report['checks'])
            test_factory_batch(page, report['checks'])
            test_mcp_service(page, report['checks'])
            test_a1_partitions(page, report['checks'])
            test_saved_platforms(page, report['checks'])
            test_saved_platform_scroll(page, report['checks'])
            page.reload()
            page.locator('.imager-app-tabs button').first.click()
            page.keyboard.press('Meta+k' if args.platform=='macos' else 'Control+k')
            expect(page.get_by_role('searchbox',name='搜索芯片型号或板名')).to_be_focused()
            report['checks'].append('当前平台搜索快捷键将焦点移至可见目标搜索框')
            expect(page.locator('.v2-foot-actions .v2-primary')).to_be_disabled()
            expect(page.locator('[data-medium][aria-pressed=true]')).to_have_count(0)
            capture('target-home')
            scope=page.get_by_role('combobox',name='搜索范围')
            scope.select_option('series')
            search=page.get_by_role('searchbox',name='筛选当前系列型号')
            search.fill('RK3576')
            expect(page.locator('[data-model]')).to_have_count(0)
            search.press('Meta+k' if args.platform=='macos' else 'Control+k')
            expect(scope).to_have_value('all')
            expect(page.locator('[data-model="RK3576"]')).to_be_visible()
            page.reload()

            test_pages(page,report['checks'],capture)
            test_last_successful_image(page, report['checks'])
            test_reselect_local_image(page, report['checks'])
            test_k230_medium(page, report['checks'])
            assert not report['pageErrors'], report['pageErrors']
            shells=[row for row in report['geometry'] if row['page'] in ('target-home','device-overview')]
            assert len(shells)==2 and all(abs(shells[0][k]-shells[1][k])<=1 for k in ('headerHeight','brandHeight','railWidth')), shells
            report['passed']=True
            for old in ('failure.png','failure.txt'):
                (args.output/old).unlink(missing_ok=True)
        except Exception:
            page.screenshot(path=args.output/'failure.png')
            (args.output/'failure.txt').write_text(page.locator('body').inner_text(),encoding='utf8')
            report['passed']=False
            raise
        finally:
            report['finishedUtc']=datetime.now(timezone.utc).isoformat()
            (args.output/'pages.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf8')
            browser.close()
            server.shutdown()
