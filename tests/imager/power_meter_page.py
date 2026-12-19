"""Offline smoke test for the built port page. Never contacts the device or MCP."""
import os
import sys
from pathlib import Path
from urllib.parse import unquote, urlparse
from playwright.sync_api import sync_playwright, expect

dist, output = (Path(p).resolve() for p in sys.argv[1:3])
output.mkdir(exist_ok=True, parents=True)

def serve(route):
    url = urlparse(route.request.url)
    path = (dist / unquote(url.path.lstrip("/"))).resolve()
    if url.hostname == 'lynx.invalid' and dist in path.parents and path.is_file():
        route.fulfill(path=path)
    else:
        route.abort()

mock = r"""
window.board=(id,name,gpio,port)=>({id,name,serial:{port},power:{
  controllerId:'meter',gpio,activeHigh:true,agentControl:true}});
const fixture=(physical,selected,boards)=>({physical,selected,enabled:true,agentFlash:true,
  routes:{[selected]:physical},boards:{[selected]:boards}});
window.station={powerControlEnabled:true, recipes:{F101:{}},busy:[],reservedPorts:[],ports:{
  'USB 端口 9.1':fixture('1','T153 · eMMC',[board('a','默认',4,'COM12')]),
  'USB 端口 9.2':fixture('2','RK3576 · eMMC',[board('b','默认',6,'COM51'),board('c','CM5',7,'COM35')]),
  'USB 端口 9.4':fixture('3','i.MX6ULL · eMMC',[{id:'d',name:'默认'}])}};
window.polls=0;
window.effects=[];
window.rows=[['b',6,0.1264,5.012],['c',7,0.5048,4.856],['a',4,0.2372,4.975]].map(([board,gpio,currentA,busVoltageV])=>({
  board,controllerId:'meter',gpio,sample:{status:'ok',relayGpio:gpio,busVoltageV,currentA,powerW:busVoltageV*currentA}
}));
window.__TAURI_INTERNALS__={metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},
 transformCallback:()=>1,unregisterCallback:()=>{},convertFileSrc:x=>x,
 invoke:async(cmd,args={})=>{
  if(cmd==='plugin:event|listen')return 1;
  if(cmd==='plugin:window|is_decorated')return false;
  if(cmd==='plugin:app|version')return '0.1.0-rc.17';
  if(cmd==='plugin:fs|exists')return false;
  if(cmd==='plugin:fs|read_text_file')return '{"firstLaunchComplete":true}';
  if(cmd==='station_activity')return {jobs:[],ports:[],devices:[]};
  if(cmd==='station_state')return structuredClone(station);
  if(cmd==='station_online_ports')return [];
  if(cmd==='station_power_samples'){window.polls++;return structuredClone(rows)}
  if(cmd==='station_set_power_control'){station.powerControlEnabled=args.enabled;return}
  if(cmd==='station_bind_power'){
    const b=station.ports[args.name].boards[args.target.product].find(v=>v.id===args.target.board);
    if(!!b.agentPowerReadOnly!==args.readOnly.expected)throw Error('stale grant');
    b.agentPowerReadOnly=args.readOnly.enabled;
    b.power=args.binding;
    return;
  }
  if(/power|ch347/.test(cmd))effects.push(cmd);
  return null;
 }};
window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:()=>{}};
"""

with sync_playwright() as p:
    browser = p.chromium.launch(executable_path=os.getenv("LYNX_HEADLESS"),headless=True,
                                args=["--disable-background-networking"])
    for width, height in [(1280,768),(1090,720)]:
        page = browser.new_page(viewport={"width":width,"height":height})
        page.set_default_timeout(6000)
        page.route("**/*",serve)
        page.add_init_script(mock)
        errors=[]
        page.on("pageerror",lambda e: errors.append(str(e)))
        def button(name):
            return page.get_by_role('button', name=name, exact=True)
        try:
            page.goto("https://lynx.invalid/index.html",wait_until="domcontentloaded")
            page.wait_for_timeout(700)
            if not button('端口管理').is_visible():
                button('开始使用').first.click()
            button('端口管理').click()
            toggle=page.get_by_role('switch',name='电压电流检测')
            expect(toggle).not_to_be_checked()
            voltages=page.locator(".port-voltage-value")
            expect(voltages).to_have_count(0)
            assert page.evaluate("polls")==0
            toggle.click()
            values=page.locator(".port-current-value")
            expect(values).to_have_text(["237.2 mA","126.4 mA","504.8 mA"])
            expect(voltages).to_have_text(["4.975 V","5.012 V","4.856 V"])
            assert page.locator('.ports-list').evaluate("el=>el.scrollWidth<=el.clientWidth+1")
            assert page.locator('.port-meter-summary').evaluate_all("""items=>items.every(item=>
                item.getBoundingClientRect().right <= item.closest('.port-board').getBoundingClientRect().right + 1)""")
            page.screenshot(path=output/f"meter-{width}.png",animations='disabled')
            page.locator('.port-board-power > button').nth(1).click()
            details=page.locator('.port-meter-values')
            expect(details).to_contain_text('5.012 V')
            expect(details).to_contain_text('0.634 W')
            page.screenshot(path=output/f"details-{width}.png",animations='disabled')
            page.get_by_role("switch",name="允许 Agent 控制此板电源").uncheck()
            read_only=page.get_by_role("switch",name="允许 Agent 仅读取电源数据")
            expect(read_only).not_to_be_checked()
            read_only.check()
            button('保存绑定').click()
            expect(page.get_by_text("仅读取电源数据",exact=True)).to_be_visible()
            assert page.evaluate("""()=>{const [b,c]=station.ports['USB 端口 9.2'].boards['RK3576 · eMMC'];
                return b.agentPowerReadOnly && !b.power.agentControl && c.power.agentControl && !c.agentPowerReadOnly}""")
            page.locator('.port-board-power > button').nth(1).click()
            expect(read_only).to_be_checked()
            expect(details).to_contain_text('5.012 V')
            page.screenshot(path=output/f"mcp-power-{width}.png",animations='disabled')
            # Simulated load on one board. The other board on the same port must not change.
            page.evaluate("Object.assign(rows[0].sample,{busVoltageV:4.735,currentA:1.25,powerW:4.735*1.25})")
            expect(voltages).to_have_text(["4.975 V","4.735 V","4.856 V"])
            expect(values.nth(1)).to_have_text("1250.0 mA")
            expect(details).to_contain_text("4.735 V")
            expect(details).to_contain_text("5.919 W")
            page.evaluate("Object.assign(rows[1].sample,{busVoltageV:12.125,currentA:-5.1,powerW:12.125*-5.1})")
            expect(values.nth(2)).to_have_text("-5100.0 mA")
            expect(voltages.nth(2)).to_have_text("12.125 V")
            assert values.nth(2).evaluate("""el=>el.getBoundingClientRect().right <=
                el.closest('.port-board').getBoundingClientRect().right + 1""")
            page.evaluate("rows[0].sample=null;rows[0].error='绑定的电源控制器已离线'")
            expect(values.nth(1)).to_have_text("已离线")
            expect(voltages).to_have_text(["4.975 V","12.125 V"])
            expect(details).to_have_count(0)
            expect(page.locator('.port-meter-note')).to_contain_text("已离线")
            page.keyboard.press('Escape')
            page.evaluate("rows[1].controllerId='different';Object.assign(rows[2].sample,{busVoltageV:0,currentA:0,powerW:0})")
            expect(values).to_have_text(["0.0 mA","已离线","已暂停"])
            expect(voltages).to_have_text(["0.000 V"])
            page.evaluate("""()=>{let p=station.ports['USB 端口 9.2'];
                p.selected='替换配置';p.routes[p.selected]='2';p.boards[p.selected]=[board('other','默认',6,'COM21')]}""")
            expect(values).to_have_text(["0.0 mA","已暂停"])
            expect(voltages).to_have_text(["0.000 V"])
            page.get_by_role("switch",name="电源控制").click()
            expect(toggle).to_have_count(0)
            expect(values).to_have_count(0)
            expect(voltages).to_have_count(0)
            n=page.evaluate("polls")
            page.wait_for_timeout(1150)
            assert page.evaluate("polls")==n
            page.get_by_role("switch",name="电源控制").click()
            expect(toggle).not_to_be_checked()
            page.locator('.port-board-power > button').first.click()
            button('开启电压电流检测').click()
            expect(details).to_contain_text('0.0 mA')
            expect(details).to_contain_text('0.000 V')
            page.keyboard.press('Escape')
            button('工作台概览').click()
            n=page.evaluate("polls")
            page.wait_for_timeout(1150)
            assert page.evaluate("polls")==n
            assert not page.evaluate("effects") and not errors,errors
            print('PASS',width,'opt-in, channels, voltage drop, details, read-only grant, loss, zero, stale binding, power off, leave')
        except Exception:
            page.screenshot(path=output/f'error-{width}.png')
            print(errors[:2], page.locator('body').inner_text()[:260])
            raise
        finally:
            page.close()
    browser.close()
