"""Offline serial console integration against the built Imager frontend."""
from pathlib import Path
import os
import sys
from urllib.parse import urlparse, unquote
from playwright.sync_api import sync_playwright, expect

dist, output = (Path(p).resolve() for p in sys.argv[1:3])
output.mkdir(parents=True, exist_ok=True)

def serve(route):
    url = urlparse(route.request.url)
    path = (dist / unquote(url.path.lstrip("/"))).resolve()
    if url.hostname == "lynx.invalid" and dist in path.parents and path.is_file():
        route.fulfill(path=path)
    else:
        route.abort()

mock = r"""
const calls=window.calls=[], sessions=window.sessions={}, encoder=new TextEncoder();
const devices=window.mockDevices=['COM7','COM12','COM18'].map((name,i)=>({
 name,vid:6790,pid:21971,serialNumber:'demo'+i,interfaceNumber:i,
 description:'USB Serial Port '+String.fromCharCode(65+i),manufacturer:'WCH'
}));
const board={id:'id',name:'默认',serial:{...devices[0],port:'COM7'}};
const station=window.testStation={ports:{'USB 端口 9.2':{boards:{'RK3576 · eMMC':[board]},selected:'RK3576 · eMMC',enabled:true}},
 recipes:{}, busy:[], reservedPorts:[], endpoint:null, lanEnabled:false};
window.addFrame=(port,source,text)=>{
 const s=sessions[port], data=typeof text==='string'?[...encoder.encode(text)]:text;
 s.frames.push({source,data});
 s[source==='rx'?'rx':'tx']+=data.length;s.endCursor++;
};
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
  if(cmd==='serial_list_ports')return structuredClone(devices);
  if(cmd==='serial_console_action'){
    const a=args.action; calls.push(a);
    const port=a.device?.name || a.port;
    if(a.kind==='open'){
       if(port==='COM18')throw 'PORT_BUSY:COM18';
       sessions[port]={port,baudRate:a.baudRate,connected:true,sessionId:port+'-'+calls.length,
        access:'off',rx:0,tx:0,endCursor:0,frames:[]};
    }else{
       if(sessions[port].sessionId!==a.sessionId)throw Error('stale');
       if(a.kind==='share')sessions[port].access=a.access;
       if(a.kind==='close')delete sessions[port];
       if(a.kind==='send')addFrame(port,'user',a.text);
    }
    return;
  }
  if(cmd==='serial_console_view'){
    const s=sessions[args.port];
    return structuredClone({sessions:Object.values(sessions).map(({frames,...v})=>v),
     output:s?{sessionId:s.sessionId,port:s.port,lost:false,hasMore:false,nextCursor:s.endCursor,
      frames:s.frames.slice(args.sessionId===s.sessionId?args.cursor:0)}:null});
  }
  return null;
 }};
 window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:()=>{}};
"""

with sync_playwright() as p:
    browser=p.chromium.launch(executable_path=os.getenv("LYNX_HEADLESS"),headless=True,
                              args=["--disable-background-networking"])
    for width,height in ((1280,768),(1090,720)):
        page=browser.new_page(viewport={"width":width,"height":height})
        errors=[]
        page.on("pageerror",lambda e: errors.append(str(e)))
        page.route("**/*",serve)
        page.add_init_script(mock)
        page.set_default_timeout(5000)
        def button(name):
            return page.get_by_role("button",name=name,exact=True)
        def select(port):
            page.locator(".uart-list button").filter(has_text=port).click()
        try:
            page.goto("https://lynx.invalid/index.html",wait_until="domcontentloaded")
            page.wait_for_timeout(750)
            if not button('串口管理').is_visible():
                page.get_by_role('button',name='开始使用').first.click()
            button('串口管理').click()
            expect(page.locator('.uart-list button')).to_have_count(3)
            expect(page.locator('.uart-connect')).to_contain_text('RK3576')
            assert page.evaluate('calls.length')==0
            expect(button("只读")).to_be_disabled()
            page.get_by_label('波特率').select_option("1500000")
            button('打开串口').click()
            expect(button("关闭")).to_have_attribute("aria-pressed","true")
            expect(button("可收发")).to_be_disabled()
            page.evaluate("testStation.endpoint='http://localhost:8766/mcp'")
            button('只读').click()
            expect(button("只读")).to_have_attribute("aria-pressed","true")
            log=page.locator('.uart-terminal pre')
            page.evaluate("""()=>{
                addFrame('COM7','rx','\\x1b[32mOpenWrt\\x1b[0m 25.12.6  /  DshanPi A1\\r\\n');
                addFrame('COM7','rx',[0xe5,0x90]);
            }""")
            expect(log).to_contain_text("OpenWrt 25.12.6")
            expect(log).not_to_contain_text("[32m")
            page.evaluate("addFrame('COM7','rx',[0xaf,0xe5,0x8a,0xa8])")
            expect(log).to_contain_text("启动")
            button("暂停").click()
            page.evaluate("addFrame('COM7','rx','完成\\r\\n')")
            page.wait_for_timeout(350)
            expect(log).not_to_contain_text("完成")
            button("继续").click()
            expect(log).to_contain_text("启动完成")
            button("可收发").click()
            expect(button("可收发")).to_have_attribute("aria-pressed","true")
            page.evaluate("""()=>{
                addFrame('COM7','agent','uname -m\\r');
                addFrame('COM7','rx','aarch64\\r\\n');
            }""")
            expect(log).to_contain_text("[Agent 发送] uname -m")
            field=page.get_by_label("发送内容")
            field.fill("uptime")
            field.press("Enter")
            expect(log).to_contain_text("[本机 发送] uptime")
            assert page.evaluate('calls.at(-1).text')=="uptime\r\n"
            page.evaluate("addFrame('COM7','rx',' 18:10:02 up 3 min,  load average: 0.02, 0.05, 0.01\\r\\n')")
            expect(log).to_contain_text("load average")
            assert page.locator(".uart-page").evaluate("e=>e.scrollWidth<=e.clientWidth+1 && e.scrollHeight<=e.clientHeight+1")
            page.screenshot(path=output/f"serial-{width}.png")
            select("COM12")
            expect(page.get_by_label('波特率')).to_have_value("115200")
            button("打开串口").click()
            expect(button("关闭串口")).to_be_visible()
            expect(button("关闭")).to_have_attribute("aria-pressed","true")
            expect(log).not_to_contain_text("OpenWrt")
            page.evaluate("addFrame('COM7','rx','background')")
            select("COM7")
            expect(log).to_contain_text("background")
            button("清屏").click()
            expect(log).not_to_contain_text("background")
            page.evaluate("addFrame('COM7','rx','new line')")
            expect(log).to_contain_text("new line")
            button("工作台概览").click()
            page.evaluate("addFrame('COM7','rx','while away')")
            button("串口管理").click()
            select("COM7")
            expect(log).to_contain_text("while away")
            expect(log).not_to_contain_text("background")
            assert page.evaluate("calls.filter(a=>a.kind==='open').length")==2
            button("关闭").click()
            expect(button("关闭")).to_have_attribute("aria-pressed","true")
            page.evaluate("sessions.COM7.connected=false")
            expect(page.locator(".uart-terminal")).to_contain_text("共享已停止")
            expect(button("发送")).to_be_disabled()
            button("关闭串口").click()
            expect(button("打开串口")).to_be_visible()
            select("COM18")
            button("打开串口").click()
            expect(page.locator(".uart-page [role='alert']")).to_contain_text("已被占用")
            page.evaluate("mockDevices.length=0")
            button('刷新串口').click()
            select("COM12")
            button("关闭串口").click()
            expect(page.locator(".uart-list")).to_contain_text("未发现串口")
            expect(button("打开串口")).to_be_disabled()
            assert not errors,errors
            print("PASS",width,"navigation, sharing, UTF-8, pause, send, switch, disconnect, busy")
        except Exception:
            print("error",width,errors[:3],page.locator("body").inner_text()[:380])
            page.screenshot(path=output/f"error-{width}.png")
            raise
        finally:
            page.close()
    browser.close()
