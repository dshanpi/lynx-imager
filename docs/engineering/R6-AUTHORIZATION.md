# LYNX Imager R6 · DshanPi A1 提前授权

此 Windows x64 便携包供可信的 RK 联调父进程使用。先完成短时配对和本机确认，再开始长时间的镜像准备和备份。也可以单独记住授权并退出，等需要升级时再连接。默认不会主动请求或创建授权。

## 第一次使用

1. 等原维护任务正常结束。R5 和 R6 共用授权、备份和互斥锁，不可同时接管。不要结束运行中的维护进程或删除锁。若有待恢复任务，优先处理原任务。
2. 解压到新目录，使用 Python 3.10 或以上的新进程，从该目录导入随包模块。沿用 R4/R5 的 RAM 代理、配对过程和桥接对象。不要替换安装版或只替换旧目录中的 EXE。直接双击 EXE 不会启动维护。
3. 原软件须已启用且明确授权唯一 USB 8 物理路径的 RK3576 eMMC 配置。传入该记录的精确 `port` 和 `product`。父进程负责 COM114 身份核对、独占和固定的 TLS 会话。每次连接消费一个 bridge，退出上下文后桥已关闭。
4. 在下列两种方法中选择一种。首次符合条件时，LYNX 在本机显示设备、签名密钥和范围。核对后由本人勾选、输入本次核对码并按「确认并记住授权」。按钮初始禁用。窗口等待 300 秒，早于镜像准备和备份。拒绝、关闭和超时均不会创建授权。
5. 授权经复核并保存成功后立即生效。即使随后不升级或备份失败，已保存的授权仍然有效。再次遇到完全匹配的范围将直接复用。同机同账户只保留一份授权，更换范围需要本人重新确认替换。恢复始终单独确认。

## 只提前授权

下列代码放在已有 RK 父进程的独占配对之后。使用 `linux-ram`，可让本次证明声明 `read_only=True`。本次仅核对授权、设备、MBR 和分区头，无需镜像，不创建系统备份，不申请设备写许可。只读会话保持只读。原 R3 `linux-ro` 不支持此操作。

```python
from a1_ram import preauthorize_only

receipt = preauthorize_only(bridge, port=port, product=product)
assert receipt["matched"] and receipt["restore_requires_local_confirmation"]
print(receipt["mode"], receipt["saved"])
```

第一次保存成功返回 `local_preauthorization` 和 `True`。匹配旧授权返回 `remembered` 和 `False`，表示复用了原记录。两者都含 `grant_id`、`original_job`、`scope_sha256` 和 `key_spki_sha256`。用这些字段核对任务日志。请勿记录令牌、核对码或完整私有请求。

## 在同一会话中先授权再升级

**下列调用会主动申请真实写入。匹配授权后不再等待二次确认。** 请先完成业务备份并确认升级目标。使用新建的、允许维护的 RAM 配对会话。若已单独授权，此调用再次复核范围并固定授权编号，没有额外弹窗。

```python
from a1_r6_example import update

grant, result, verified = update(bridge, port, product, image)
assert verified["verified"] and grant["grant_id"] == result["authorization"]["grant_id"]
```

自有脚本可以仅修改原来的上下文入口，保留原有业务数据另存和板端核验逻辑。

```python
from a1_ram import connect, plan_and_backup, request_update

with connect(bridge, port=port, product=product, preauthorize=True) as (mcp, target):
    if target["read_only"]:
        raise RuntimeError("本次只读，已完成授权复核")
    receipt = target["preauthorization"]
    plan, saved = plan_and_backup(mcp, target, image)
    # 在此保留原脚本对 p3 私有副本及其他业务数据的检查
    result, verified = request_update(mcp, plan, saved)
```

可给 `connect`、`preauthorize_only` 和 `update` 传入 `progress=callback`，接收任务状态。不要在回调中阻塞或自动重试。默认 `connect(...)` 保留 R5 的被动行为，未登记时仍可能在备份后要求本机确认。需要提前确认的脚本应显式传入 `preauthorize=True`。使用早期版本 EXE 或不兼容的记录时，提前授权入口直接停止。

## 状态和撤销

- 新目录运行 `python -B a1_r6_example.py` 只读取本机授权清单，不启动配对或维护。等效于 `local_authorization_status()` 或 `lynx-imager-ui-r6.exe --a1-authorization-status`。清单中的 `stored` 仅表示文件可用。只有在线重新配对才可确定 `matched`。
- 退出维护会话后打开同目录「管理 A1 升级授权.cmd」查看或撤销，默认保持不变。撤销保留备份。若记录损坏，先在管理窗口撤销，再重新核对。
- R6 只在私有父子管道新增 `request_preauthorization`，只接受本次 `lynx_inspect` 的 `session_id`。请求只产生任务票据，使用原 `lynx_job` 轮询。MCP 仍为原有 10 个 RAM 工具，不提供授予、代点或撤销接口。
- `lynx_inspect.preauthorization` 表示这次配对是否可提前登记。只读时原 `authorization` 仍为 `ineligible`。成功任务返回原会话、原只读状态、空 `touched`、`wrote_device=false` 和授权依据。任务成功后 300 秒内进入下一步，备份运行时间不占本机确认时限。
- 若任务失败，请查看 `UIError.ui` 的任务摘要和本机记录。授权变化时本次升级停止，不降级为延迟弹窗。未知结果先核实任务状态，勿自动重试。

| 原因 | 任务状态 | Python 错误 |
| --- | --- | --- |
| 本人拒绝或关闭确认窗 | DECLINED | A1_APPROVAL_DECLINED |
| 等待本机确认超时 | TIMED_OUT | A1_APPROVAL_TIMEOUT |
| 调用方取消 | CANCELLED | A1_CANCELLED |
| 不支持提前授权、记录无效或有待恢复任务 | 未开始或检查失败 | A1_PREAUTHORIZATION_UNAVAILABLE 或 A1_FAILED |

## 固定边界

- R5/R6 共用 `%LOCALAPPDATA%\com.dshanpi.lynximager.a1-ram-r5\`。Windows 当前用户 DPAPI 保护 `a1-consent-v1.dpapi`，`a1-partition-backups` 保留备份和任务记录。不复制、同步或手工编辑授权。R4 数据仍在 R4 原目录。
- 限 DshanPi A1、RK3576、eMMC 用户区、原端口和产品绑定、物理 USB 8、COM114、CID、MBR、容量、p3 UUID、相同签名密钥及保护策略。每次都检查 RAM 根、启动身份、无可写挂载、p3 未挂载、无交换。LYNX 依赖可信 Windows 账户、父进程和板端代理，不自行访问串口或核验 TLS 证书。
- 每次升级仍验证镜像及同目录的 `a1-layout.json` 和 `a1-layout.json.sig`。Ed25519 SPKI SHA-256 为 `8da8e2fd5055c7daf82e71b7b99c177c886a37478d540f7edb290546b1d21a55`。允许不同镜像摘要，未限定版本号递增，同密钥签名的合规旧版本也可能匹配。
- 每次更新前重新备份前 2176 MiB 的引导区、p1、间隙和 p2。p3 在 LYNX 中全量计算 SHA-256，不保存文件副本。需要独立的 p3 私有备份时沿用父进程的另存流程。p2 上的可写系统配置将被覆盖。
- 严格按 p2 → p1 执行，写后读回并核验五个区域，保留引导区、间隙和 p3。没有整盘、擦除、重启、电源控制或通用写接口。板端数据协议见 `R4-PROTOCOL.md`，本版的启动、目录和授权规则以本文为准。
