# LYNX Imager R5 · A1 保数据升级授权

Windows x64 独立联调版，配合 Python 3.10+ 和 RK 侧现有的可信 RAM 维护桥。保持 R4 的十个 MCP 工具及私有双管道协议。R5 未集成到常规安装版。不启动普通桌面实例，不复用旧 MCP 监听端口或令牌。

## 第一次使用

1. 结束同一块板子的旧维护会话。确认此前没有待恢复的 R4 任务。R5 的记录、备份和锁与 R4 分开，处理旧任务请使用原版本和原备份。两版不能同时接管同一块板。
2. 将整个 ZIP 解压到新目录。从该目录加载随包的 `lynx_ui_test.py`、`a1_ram.py` 和 `a1_linux_backup.py`。若脚本此前导入过 R4，先用新 Python 进程加载 R5 适配层。沿用原来的板端服务、配对过程和桥接对象，不要重命名 EXE。直接双击 EXE 不会启动维护。
3. 原软件中应已有唯一、启用且允许 Agent 烧录的 USB 8 绑定和选中的 RK3576 eMMC 产品。配对使用 COM114。R5 只读取原有配置，不授予或修改端口权限。检查设备身份、备份计划和镜像来源。
4. 首次请求更新需在本机 LYNX 窗口核对并输入本次确认码。**记住这块 A1 的保数据升级授权**默认未选。只有用户主动勾选，完成确认且写入和五个区域校验成功，才会保存。选择单次写入、拒绝、取消、超时、失败或恢复都不会创建授权。只保留一份本机授权，主动选择记住另一份时会提示替换。
5. 后续仍需独占配对、预览、完整备份和显式请求 `lynx_write`。匹配有效授权时直接执行，无需等待弹窗或填写确认码。**请勿把写入请求当作预演**。本机授权并不触发自动升级，不授予远程客户端审批权。

## 只读查询

可直接在解压目录的新 PowerShell 中运行，无需连接开发板。示例脚本直接运行只查本机授权。供原 RK 父进程导入的 `preview` 仅预览，`update` 会请求真实写入。

```powershell
python -B .\a1_r5_example.py
```

该方法用私有标准管道调用 `--a1-authorization-status`，只读本机授权文件，不启动工作台、MCP 或硬件服务。`stored` 表示存在可读取的记录，不代表当前设备已匹配。本机库存状态为 `stored`、`not_enrolled` 或 `invalid_record`。不会输出密钥、MCP 令牌或设备原始 CID。

已配对时，`lynx_inspect` 的 `authorization` 字段反映本次设备的匹配状态。Python 调用示例如下，变量 `bridge`、`port`、`product` 由原 RK 联调脚本提供。每个 `connect` 使用新的独占连接，退出后会关闭桥。

```python
from a1_ram import connect, authorization_status

with connect(bridge, port=port, product=product) as (mcp, target):
    status = authorization_status(target)
    print(status["matched"], status["reason"])
```

| 字段或状态 | 含义 |
| --- | --- |
| `matched` | 当前设备与已保存授权一致。实际写入时还会复核镜像、备份和设备 |
| `reason=not_enrolled` | 没有保存授权 |
| `reason=scope_mismatch` | 当前范围不同，不能继承 |
| `reason=ineligible` | 只读、待恢复或不满足更新条件，不能使用免确认 |
| `reason=invalid_record` | 授权文件不可解密或无效，需先在管理窗口撤销旧记录才能重新记住 |
| `can_remember` | 符合条件的本机确认窗口可展示勾选项。这个字段不提供授权入口 |
| `scope_sha256` | 本次范围的摘要，不包含本次启动 ID 或镜像哈希 |
| `grant_id`、`created_at`、`original_job` | 匹配的授权编号、创建时间（Unix 秒）和首次任务 |

## 保留 R4 调用顺序

只预览时使用下面的独立会话。不要调用写入请求。

```python
from a1_ram import connect, plan_and_backup
with connect(bridge, port=port, product=product) as (mcp, target):
    plan, _ = plan_and_backup(mcp, target, image, preview_only=True)
```

确认要更新时才使用下列流程。维持 R4 已有的原始备份、板端校验及恢复保障。调用方如有额外 p3 私有副本策略，应继续独立保留。示例不打印完整请求、凭据或设备数据。

```python
from a1_ram import connect, authorization_status, plan_and_backup, request_update

def upgrade(bridge, port, product, image, progress=None):
    with connect(bridge, port=port, product=product) as (mcp, target):
        status = authorization_status(target)
        if target["read_only"] or not target["compatible"]:
            raise RuntimeError("当前设备不能升级")
        plan, saved = plan_and_backup(mcp, target, image, progress=progress)
        # 此行可能立即写入。每个任务只提交一次。
        result, verified = request_update(mcp, plan, saved, progress=progress)
        decision = result["authorization"]
        if decision != verified["authorization"] or not verified["verified"]:
            raise RuntimeError("请核对本次任务报告，勿重复提交")
        return status["reason"], decision["mode"], decision.get("saved"), decision.get("grant_id")
```

`lynx_job.authorization`、成功结果 `result.authorization` 及 `lynx_verify.authorization` 均可查看决策依据。模式包括 `local_once` 单次批准、`local_remember` 本次选择记住、`remembered` 复用授权。首次以 `saved=true` 为准。若 `saved=false`，请检查 `save_error`，不要为保存授权而重复写入。任务包含本次镜像和计划摘要、备份编号、决策时间及范围。首次记录的 `matched=false` 表示当时尚无匹配授权。自动执行时 `approval_wait_ms=0`。任务故障时先查询原任务和日志，禁止自动重试。

## 查看和撤销

关闭 R5 维护会话后，双击 **管理 A1 升级授权.cmd**，或运行下列命令。

```powershell
.\lynx-imager-ui-r5.exe --manage-a1-authorizations
```

窗口仅显示已有授权和撤销选项。默认选择“否”。撤销后不会删除备份或任务记录。要再次启用，需要在下一次合规更新的本机窗口重新勾选和确认。MCP 和私有 UI 测试命令均无授予、撤销或代点接口。管理窗口与 R5 维护实例互斥，不能在写到一半时撤销。

- Windows 当前用户目录为 `%LOCALAPPDATA%\com.dshanpi.lynximager.a1-ram-r5\`。使用本机用户作用域 DPAPI 保存 `a1-consent-v1.dpapi`。不复制授权文件，不将此目录同步至其他机器。
- 备份和恢复日志在 `a1-partition-backups\<backup_id>\`，任务审计在 `a1-partition-backups\jobs\<job_id>.json`。随会话退出保留。日志有本机路径与设备摘要，不应公开。
- 签名核验使用 A1 工程 Ed25519 公钥，SPKI SHA-256 为 `8da8e2fd5055c7daf82e71b7b99c177c886a37478d540f7edb290546b1d21a55`。仅接受与镜像同目录的 `a1-layout.json` 和 `a1-layout.json.sig`。镜像哈希可以变化，但仍需逐次验签、校验文件和分区。当前策略按密钥、布局、设备授权，不比较版本号，同密钥签署且符合策略的旧版本也可能匹配。
- 限 DshanPi A1、RK3576、eMMC 用户区、USB 8 原绑定路径及配置、COM114、CID 摘要、实读 MBR、容量和 p3 UUID。只接受独占的 linux-ram 配对会话，启动身份必须全程一致。每次都检查 RAM 根、无可写挂载、p3 未挂载、无交换及原端口授权。父进程负责真实串口、设备证明和固定 TLS 通道。LYNX 不单独探测物理 USB 或验证父进程持有的板端证书。信任边界包含本机 Windows 账户、父进程及板端代理。
- 完整备份前 2176 MiB 的引导区、p1、间隙、p2，p3 全量计算 SHA-256，不自动保留 p3 文件副本。写前核验备份和来源，固定执行 p2 → p1，逐区同步并完整读回，再核验引导区、间隙及整个 p3。覆盖 p2 会替换可写配置，须另存重要配置。
- 仅限上述保数据升级。恢复始终逐次本机确认。不允许整盘、擦除、其他分区、任意位置写入、电源操作或重启。保留原 R3 只读模式。传输帧、桥接方法和板端限制参见随包的 `R4-PROTOCOL.md`，R5 的授权判定、启动程序和目录以本文为准。
