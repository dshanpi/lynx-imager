# LYNX Imager R3 本机 UI 测试接口

适用于 Windows x64、WebView2 和 Python 3.10 及以上版本。只需 Python 标准库。请完整解压便携包，在 `lynx_ui_test.py` 所在目录执行。可执行文件只接受父进程的管道启动，双击会直接退出。

## 运行

```powershell
python -B .\lynx_ui_test.py
python -B .\ui_test_r3.py
```

第一条运行空白配置的冒烟测试，第二条运行端到端回归。两者均不扫描 USB 或串口。冒烟测试返回一行 JSON，输出中的地址仅在测试期间有效。脚本退出后该监听已关闭。

实板验收人员可显式读取当前 Windows 用户保存的固定端口和选中产品，先核对授权。此命令也只查配置，不访问设备。

```powershell
python -B .\lynx_ui_test.py --authorized-a1
```

在持续运行的脚本中使用以下方式。所有操作都在同一个 `with` 块中执行。服务每次启动生成新凭据，请勿记录管道原文、请求头或客户端内部属性。

```python
from lynx_ui_test import LynxUI

with LynxUI(authorized=True) as ui:
    assert ui.ready()["page"] == "home"
    page = ui.open_mcp()
    print(page["ports"])
    active = ui.start_mcp()
    assert active["endpoint"] == ui.state()["endpoint"] and not active["lan"]
    with ui.connect() as mcp:
        assert "lynx_inspect" in mcp.tools()
        ports = mcp.call("lynx_ports")
        assert not ports.get("isError")
        # 实板授权后，在这里执行只读流程并检查每个工具的 isError 和 content。
    ui.stop_mcp()
```

`mcp.call` 返回 MCP 的原始工具结果，业务失败时检查 `isError` 和 `content`。选定唯一的 `enabled && authorized && !busy` 项后，用其 `port` 和 `product` 原值调用。多块设备时须由操作者确定目标，不能默认选第一块。以下步骤仅供已获实板授权的会话使用。

- `mcp.call("lynx_detect", port=target["port"])` 仅允许按固定端口检测。
- `mcp.call("lynx_inspect", port=target["port"], product=target["product"], storage="emmc-user")` 检查物理路径、唯一性、介质、容量和读取能力。保留 R2 的无数据握手修复。遇到 `ROCKUSB_READ_LBA_DISABLED`、`ROCKUSB_READ_FILL` 或其他错误即停止。未建立会话时不可预览或备份。
- 成功后应确认 `read_only=true`。预览用 `lynx_plan` 和相邻签名镜像，备份用 `lynx_backup`，异步任务用 `lynx_job` 查询。先用 `lynx_partition_cancel` 释放未使用的 session_id 或 plan_id，再停止服务。任务和备份位于独立的 R3 应用数据目录，以 inspect 返回的 backup_directory 为准。退出测试不会删除已导出的备份。

## 管道协议

用 `subprocess.Popen([exe, "--lynx-ui-test=empty"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, close_fds=True)` 建立父子私有管道。授权模式仅替换为 `--lynx-ui-test=authorized-a1`。两端均要求管道，控制接口不监听 TCP。输入和输出均为 UTF-8 JSON，每行一条，末尾 LF。输入含换行最多 1024 字节，单请求串行，`id` 为严格递增的正 u32。超长或截断时断开，前端响应超时 30 秒。不要将输出重定向至文件。

```json
{"id":1,"cmd":"ready"}
{"id":2,"cmd":"open_mcp"}
{"id":3,"cmd":"start_mcp"}
{"id":4,"cmd":"state"}
{"id":5,"cmd":"stop_mcp"}
{"id":6,"cmd":"exit"}
```

| cmd | 效果 |
|---|---|
| ready | 等待隐藏 WebView2 中的真实 React 工作台提交首次渲染 |
| state | 读取最近一次提交的页面、错误、服务状态、A1 端口和任务状态 |
| open_mcp | 经工作台导航进入 MCP 页，等待 station_state 的结果 |
| start_mcp / stop_mcp | 调用 MCP 页的原始按钮处理函数并等待渲染结果，重复操作幂等 |
| credentials | 仅在 MCP 页面和本机监听地址一致时返回 credentials.endpoint 和 credentials.token，推荐直接使用 ui.connect() |
| exit | 停止本实例并退出，等待子进程结束确认清理 |

常规回复含 `id, ok, ui`。其中 `ui` 含 `page`（home 或 mcp）、`ready, busy, error, endpoint, lan, task_status, ports`。端口字段为 `port, product, physical, enabled, authorized, busy`。端口列表在打开 MCP 页后可用。忙闲包含本实例持有的分区会话，不能代替现场设备探测。错误时检查顶层 `error`。未知命令、额外参数或重复序号返回 `INVALID_REQUEST`。服务未就绪时无法获取凭据。持有分区会话时显式停止或退出会返回 `A1_BUSY`。父管道关闭将取消服务并退出，请先结束任务。

## 隔离与构建

在项目根目录的 VS 开发者 PowerShell 7 环境中，可以运行 `./scripts/build-a1-ui-test.ps1 -OutputDirectory F:/LYNX/release-builds/a1-ui-new`。目标目录必须尚未创建。构建脚本会把相对路径传入 Tauri 的 frontendDist，避免 Windows 盘符被解析为外部网址，并在构建后执行空白配置回归。

建议使用随包 Python 客户端。它给每次启动分配独立的 TEMP 和 TMP，等待子进程退出后清理临时 WebView2 文件。自行实现调用方时也要管理独立临时目录，防止浏览器异步退出时留下缓存。SDK 的 UIError 携带固定错误码，若有页面快照可通过异常的 ui 属性读取。

测试入口使用独立的临时 WebView2 配置、内存 Station 和系统分配的 127.0.0.1 端口。它不抢占原有单实例锁，不加载常规硬件监听、登录、自动更新或 MCP 自启动。授权模式只读打开原应用 imager-station.sqlite，筛选当前选中的 RK3576 eMMC 配置。原有局域网设置、模板命令、镜像路径、串口和电源绑定均不导入。启动后重新授权或更换配置需重开测试实例。实际检测与分区授权检查会重新读取原绑定，拒绝已撤销、已更换或正在执行任务的目标。

网络 MCP 保留原 Bearer 鉴权。测试端仅注册上文七个工具。禁止写入、恢复、整盘烧录、切换绑定、控电和远程确认。不会启动或关闭任何其他 LYNX 实例。

构建时显式启用 Windows Cargo feature `a1-ui-test` 和前端环境变量 `VITE_LYNX_UI_TEST=1`，并设置 `LYNX_A1_READ_ONLY=1`。使用 Tauri 的 `build --features a1-ui-test --no-bundle`，指定独立的 frontendDist 和 Vite outDir，拷贝结果为 `lynx-imager-ui-r3.exe`。保留同目录 libusb-1.0.dll 和 bin 下的 OpenRockCLI、许可证及对应 DLL。普通构建不启用这些开关。不得将测试构建作为正式安装包发布。
