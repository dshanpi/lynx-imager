"""Render the built frontend under an in-memory Tauri mock; block all network."""
from pathlib import Path
import os
import sys
from urllib.parse import urlparse, unquote
from playwright.sync_api import sync_playwright

dist, output = (Path(p).resolve() for p in sys.argv[1:3])
output.mkdir(parents=True,exist_ok=True)
with sync_playwright() as p:
    browser=p.chromium.launch(executable_path=os.getenv("LYNX_HEADLESS"),headless=True, args=["--disable-background-networking"])
    def serve(route):
        url=urlparse(route.request.url)
        path=(dist / unquote(url.path.lstrip("/"))).resolve()
        if url.hostname=="lynx.invalid" and dist in path.parents and path.is_file():
            route.fulfill(path=path)
        else:
            route.abort()
    for width,height,task in ((1280,768,True),(1090,720,False)):
        page=browser.new_page(viewport={"width":width,"height":height})
        errors=[]
        page.on("pageerror",lambda e: errors.append(str(e)))
        page.route("**/*",serve)
        page.add_init_script(("window.__LYNX_AB1_TASK__=true;" if task else "")+"""
        const calls=window.calls=[];
        const state={paired:false,hasGrant:false,submitted:false};
        const status={current:'A',confirmed:'A',standby:'B',serial:'COM117',health:'healthy',data_ready:true};
        window.__TAURI_INTERNALS__={metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},
          transformCallback:()=>1,unregisterCallback:()=>{},convertFileSrc:x=>x,
          invoke:async(cmd,args={})=>{
           if(cmd==='imager_ab1'){
             const a=args.action;calls.push(a);
             if(a==='pair')state.paired=true;
             if(a==='package')state.package='dshanpi-a1.a1up';
             if(a==='grant')state.hasGrant=true;
             if(a==='status')state.report={state:'status',status};
             if(a==='preview')state.report={state:'preview',status,expected:{version:'A1-25.12.6-home-p1.5.0',sha256:'1234567890abcdef'.repeat(4)},root:'p4',target:'B'};
             if(a==='apply'){state.report.state='submitted';state.submitted=true;}
             return structuredClone(state);
           }
           if(cmd==='plugin:event|listen')return 1;
           if(cmd==='plugin:window|is_decorated')return false;
           if(cmd==='plugin:app|version')return '0.1.0-rc.17';
           if(cmd==='plugin:fs|exists')return false;
           if(cmd==='plugin:fs|read_text_file')return '{"firstLaunchComplete":true}';
           if(cmd==='station_activity')return {jobs:[],ports:[],devices:[]};
           return null;
        }};
        window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:()=>{}};
        """)
        page.set_default_timeout(5500)
        try:
            page.goto("https://lynx.invalid/index.html",wait_until='domcontentloaded')
            def button(text):
                return page.get_by_role("button",name=text,exact=True)
            if not task:
                page.wait_for_timeout(1000)
                if not button("A/B 升级").is_visible():
                    page.get_by_role("button",name="开始使用").first.click()
                button("A/B 升级").click()
            button("选择配对").click()
            button("刷新状态").click()
            button("选择文件").click()
            button("验签预览").click()
            assert button("升级到 B 槽").is_disabled()
            button("选择授权").click()
            assert button("升级到 B 槽").is_enabled()
            assert page.locator(".ab1-page").evaluate("e=>e.scrollWidth<=e.clientWidth+1")
            page.screenshot(path=output/f"preview-{width}.png")
            button("升级到 B 槽").click()
            page.get_by_text("已交接给板端",exact=False).wait_for()
            calls=page.evaluate("window.calls")
            assert calls==["start","pair","status","package","preview","grant","apply"],calls
            print(width,calls,"errors",errors[:3])
            if task:
                assert not errors
        except Exception:
            print("error",width,errors[:3],page.locator("body").inner_text()[:380])
            page.screenshot(path=output/f"error-{width}.png")
            raise
        finally:
            page.close()
    browser.close()
