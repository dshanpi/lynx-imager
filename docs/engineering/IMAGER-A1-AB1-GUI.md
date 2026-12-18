# LYNX Imager · A1 双槽升级（Windows x64）

本版沿用 v0.1.0-rc.17。请使用本次交付的完整目录或安装包。程序自带 Python 运行环境、串口库、配对后端和 AB1 验签器。无需另装 Python。配对记录、固件和本次授权由 RK 侧另行提供，勿公开上传。

## 工作台操作

1. 在左侧选择 **A/B 升级**，选择已核实的配对记录，点 **刷新状态**。需要板端串口维护环境已就绪。
2. 对照当前槽、已确认槽和数据卷状态。当前为 A 且 A 已确认、无待试启动时，更新 B（p4），反向更新 A（p2）。
3. 选择签名的 .a1up，点 **验签预览**。这一步会传输文件并在板端临时目录验签，不写系统槽。
4. 选择与本次预览一致的授权文件，核对目标，点 **升级到 B 槽** 或 **升级到 A 槽**。只交接一次。切换文件或配对后要重新预览。
5. 等待板端完成一次试启动，串口环境重新就绪后刷新。本机显示交接成功只表示板端已接受任务。需要核对新启动 ID、实际运行版本、目标槽已确认、系统健康、数据卷和原应用。

请勿对这块板使用旧版 p1/p2 写入、整盘烧录或手工切槽。共用 p1 选择器、原系统槽、分区表和 p3 均不作为升级目标。板端原有流程会先在已挂载的 p3 的 .system-backup 保存配置，再卸载数据卷。禁止将本版理解为整卷字节绝对不变。LYNX 不直接擦写 eMMC、重启或代替健康检查提交槽位。

## 由本机任务启动同一图形页面

以下为 PowerShell 参数模板。所有变量均为本机绝对路径。每次调用指定全新的结果 JSON 路径，并等待前一进程退出。配对与授权路径不含凭据正文。勿在命令行传令牌、账户或密码。

```powershell
# $exe 指向完整目录中的 lynx-imager.exe。$pair、$pkg、$grant 由 RK 侧准备。
& $exe --ab1-pair $pair --ab1-result $statusResult | Out-Null
& $exe --ab1-pair $pair --ab1-package $pkg --ab1-result $previewResult | Out-Null

# 以下一行仅用于已经获得单次授权的正式操作。不得循环调用。
& $exe --ab1-pair $pair --ab1-package $pkg --ab1-grant $grant --ab1-auto --ab1-result $applyResult | Out-Null
```

进程携带任务参数时使用同一正式 GUI 页面、隔离的窗口和受限 IPC，不启动工作台 MCP、硬件监控或其他烧录路径。带结果路径时，操作结束后关闭串口，写入临时文件并原子生成结果，约两秒后自动退出。Windows 进程退出码不能说明升级成功。若启动参数错误、结果路径已存在或不可写，可能无新文件，禁止直接重试提交。

| state | 处理 |
| --- | --- |
| status | 读取 status.current、confirmed、standby、pending、health、data_ready 和 blocked_by |
| preview | 核对 expected、target、root、preserve 和 board_verified。默认只在板端暂存 |
| submitted | 还须 accepted 为 true。job 为交接任务号，status 是提交前状态 |
| failed | 查看 error，修正问题。无权自动重试 |
| unknown 或无新结果 | 只重新连接查询状态和板端任务日志，禁止重发 |

同一授权必须匹配配对串口、USB 适配器、CID、MBR、数据卷、启动 ID、固件 SHA-256 和槽位，尚未过期。配对采用 RK 侧原有受信任记录，GUI 不签发授权，不能用旧单槽授权。授权在最终交接前由原后端改名为 .spent，每次请使用独立文件名。授权及配对文件应仅由受信任的本机任务负责保管，不能把任意来源的 JSON 当作可信授权。

本版本支持 COM1 至 COM4096 的规范名称，波特率固定 1500000。配对记录仍须匹配实际 USB 适配器，且相关 CID、容量、分区及签名检查始终保留。固定的硬件范围是 RK3576 DshanPi A1、AB1 布局、122142720 个 512 字节扇区。若一次授权已消费，结果不明或出现待试启动状态，先通过仅查询模式确认。

## 开发验证

Windows 构建机需 Rust MSVC、CPython 3.12 x64 和 pySerial 3.5。标准 npm 构建通过 scripts/ab1/prepare.mjs 编译验签器并组装隔离运行环境。正式入口按编译时摘要检查运行组件。请勿直接替换目录中的 Python 脚本、DLL 或验签器。

- tests/imager/ab1_gui_page.py 验证实际打包前端的入口和交互，浏览器网络全部拦截，IPC 使用模拟数据。
- tests/imager/ab1_gui_worker_test.py 使用合成数据，执行同一验签和授权消费逻辑。
- tests/imager/ab1_gui_exit.py 使用不存在的 COM0 模拟无效配对，检查正式窗口失败退出与不可覆盖结果。
- tests/imager/ab1_test.py 验证 A/B 双向规划、签名、布局、断线与防重放。
