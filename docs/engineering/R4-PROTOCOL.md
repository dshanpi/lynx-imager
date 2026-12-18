# LYNX R4 · DshanPi A1 RAM 维护接口 v1

只允许在独立的 R4 Windows 联调程序中显式启用。默认 R3 和 linux-ro 保持只读，不能升级权限。RK 侧负责 COM114 独占配对和板端受限 TLS 服务。禁止将任意文件、镜像快照、缓存或未经核验的网络端当成在线设备。

```python
from lynx_ui_test import LynxUI
with LynxUI(authorized=True, linux_ram=bridge) as ui:
    ui.ready()
    ports = ui.open_mcp()["ports"]
    ui.start_mcp()
    with ui.connect() as mcp:
        res = mcp.call("lynx_inspect", port=port, product=product,
                       storage="emmc-user", transport="linux-ram")
```

父进程须使用同一条经鉴权的连接，禁止断线重连、补零、重发写和更换介质。R4 不接收测试批准命令，不传令牌到日志。每条桥接调用均需有限超时，建议 25 秒以内。桥接对象接口如下。

1. `attest(challenge: str) -> dict` 必须反复在线取证。R3 全部字段加 `ram_root: true`，格式见下。配对要求串口核实同一启动、CID、MBR、板型、设备和 TLS 服务身份。整个运行期间证明必须稳定，boot_id 仅可在重新启动后的新实例中变更。写会话 read_only=false 指本次维护连接的块设备能力，默认禁止写入，仅在 begin_write 后开放批准范围。所有 eMMC 分区均不得挂载、用作交换区、由其他进程写入。RAM 根和工具不能依赖待升级的介质。
2. `read_at(offset: int, length: int) -> bytes` 与 R3 相同。单位为字节，512 对齐，连续区间正常 524288 字节，短读失败。支持反复读回。系统备份和写后校验各读一遍完整 p3，恢复时还要先核对 p3，维持长连接，等待确认时允许闲置。
3. `begin_write(permit: dict) -> bool` 仅在本机操作员确认和写前复核完成后由 LYNX 主动调用。严格检查下述字段、操作、板端身份、范围及顺序。必须返回 Python True 才开始写。每份批准一次性使用，不允许换连接复用。板端另行校验顺序、块摘要、整分区摘要、身份和范围。
4. `write_at(offset: int, data: bytes) -> int` 仅接受批准范围内按顺序完整的 524288 字节块，核对板端真实写入的 offset、长度和 SHA-256 后返回精确字节数 len(data)，否则抛错。绝不重试。板端拒绝任意偏移、越界、重放、擦除和 discard。
5. `flush() -> bool` 每个分区写完调用一次。要求板端真实落盘同步、清理读缓存或保证绕过缓存读回，并核对整分区接收摘要。返回 True。每分区写完立即由 LYNX 全量读回，读回 p2 完成才允许写 p1。
6. `end_write() -> bool` 正常路径最后一个分区 flush 后即关闭写窗口，后续仍能读取和 attest。返回 True。出错或断线时不可依赖此调用，必须在 close、异常、超时或通道断开时立即撤销写能力。
7. `close() -> None` 幂等、释放资源。失败后使用新实例重新配对并选择恢复，绝不自动重试。任何异常均抛错，禁止传输私密错误原文。

```json
{"challenge":"<原样回传>","board":"DshanPi-A1","chip":"RK3576","serial_port":"COM114","boot_id":"<Linux UUID>","cid_sha256":"<64小写十六进制>","mbr_sha256":"<64小写十六进制>","device":"/dev/mmcblk0","sector_size":512,"sectors":122142720,"read_only":false,"no_rw_mounts":true,"p3_unmounted":true,"no_swap":true,"ram_root":true}
```

begin_write 的 permit 固定如下，所有 offset、length 都是字节，摘要小写十六进制。operation 取 update 或 restore。更新仅允许完整 p2 再 p1。恢复仅限本次已触及的分区，可为仅 p2 或 p2 再 p1。每分区从 offset 开始顺序递增。permit_id 为 32 位随机小写十六进制。

```json
{"version":1,"permit_id":"<32hex>","operation":"update","boot_id":"<UUID>","cid_sha256":"<64hex>","mbr_sha256":"<64hex>","backup_id":"<32hex>","plan_sha256":"<64hex>","ranges":[{"partition":"p2","offset":134217728,"length":2147483648,"sha256":"<64hex>"},{"partition":"p1","offset":33554432,"length":67108864,"sha256":"<64hex>"}]}
```

只读演练可以直接用 R3 的 `linux_ro=bridge` 与 `transport="linux-ro"`。R4 RAM 代理在块层只读时也可用 `linux_ram=bridge`，仍须 ram_root=true，返回 read_only=true，只允许 inspect / plan / backup，不能调用写钩子，运行中不允许切换。

写流程沿用 MCP 的 lynx_plan → lynx_backup(plan_id) → lynx_write(plan_id,plan_sha256,backup_id) → lynx_job(job_id)。恢复走新实例 lynx_inspect → lynx_restore(session_id,backup_id) → lynx_job。两者均须本机人工批准。任务运行和等待批准分别计时。未授权、未配对、身份变化、校验失败、拒绝、超时均禁止继续写。请保留 R4 的独立备份目录。

## R4 联调包与调用

仅限 Windows x64，Python 3.10+。从同一目录导入 `lynx_ui_test.py`、`a1_ram.py` 和 `a1_linux_backup.py`。使用 `lynx-imager-ui-r4.exe`，只能由接口启动。双击不会提供独立操作入口。开关只在编译启用 `a1-ram-maintenance`、父进程显式传入 `linux_ram` 且子进程收到独立继承管道时生效。R3 的 `linux_ro` 与 `linux_ram` 不可混用。单一 Windows 用户一次只允许一个 R4 RAM 实例。测试版不会替换已安装程序，不复用原 MCP 端口或令牌。

`port` 和 `product` 为原 LYNX 中已启用、允许 Agent 烧录的 USB 8 绑定名和当前选中的 RK3576 eMMC 产品名。不要拿端口号或板名猜测。用 `ui.open_mcp()["ports"]` 读取。本机配置只读，设备由可信父进程经 COM114 和固定的受限连接配对。保留配对依据，不要将配对证明和维护会话日志发至公网。LYNX 不接管串口、不扫描该连接的 USB、也不独立验证父进程的 TLS 证书。协议的信任边界包括本机父程序、板端服务与各自的完整性检查。父程序必须在整个作业期间独占真实设备，无法确定身份或维护状态时立即关断会话。

### 只读演练

在板端保持内核级只读，并如实报告 `read_only=true`。此步骤允许完整备份，预览后只需退出时改用 `preview_only=True`。不得伪造可写证明、不得把 dry-run 当成写入批准。

```python
from a1_ram import connect, plan_and_backup

image = "F:/RK/A1-25.12.6/firmware/dshanpi-a1-25.12.6-docker-test.img.gz"
def status(s):
    print(s["job_id"], s["status"], s.get("stage"), s.get("done_bytes", 0))

with connect(bridge, port=port, product=product) as (mcp, target):
    if target["read_only"] is not True:
        raise RuntimeError("演练需只读代理")
    plan, saved = plan_and_backup(mcp, target, image, progress=status)
    print(saved["backup_id"], saved["p3_sha256"])
```

### 本机确认写入请求

每次开启新的维护会话都必须重新配对。确认存在独立的业务数据和系统配置备份。使用同目录含 `a1-layout.json` 和 `a1-layout.json.sig` 的工程镜像。签名清单仅描述镜像，不能授权写入。本次固件的状态为 `engineering-test-not-boot-validated`，目标原始 IMG 摘要为 `f887c1e7be3db9dd4b5d5925bb0b586d2c77664436f3132aeadc037db4d63dc2`。

```python
from a1_ram import connect, plan_and_backup, request_update

with connect(bridge, port=port, product=product) as (mcp, target):
    if not target["capabilities"]["write"]:
        raise RuntimeError("本次连接不允许更新")
    plan, saved = plan_and_backup(mcp, target, image, progress=status)
    if plan["source_sha256"] != "f887c1e7be3db9dd4b5d5925bb0b586d2c77664436f3132aeadc037db4d63dc2":
        raise RuntimeError("镜像摘要与候选版本不一致")
    # 保留编号，供断线后核对。可在此核对板端和主机计算的 p3 摘要。
    print(saved["backup_id"], saved["p3_sha256"], flush=True)
    result, verify = request_update(mcp, plan, saved, progress=status)
    print(verify["job_id"], verify["verified"], result["p3_after"])
```

`lynx_write` 仅申请操作。LYNX 自动显示本机确认页，核对端口与产品、CID、MBR、备份编号、镜像摘要和写入范围。操作员须勾选核对项、输入当次提示词并亲自确认。拒绝、关闭窗口、超时、进程断开或证明变化都不能继续写。MCP 和 UI 测试命令均无批准接口。审批后会再次复核备份、镜像、设备和目标范围，通过后才发送 `begin_write`。p2 写完必须完整同步、读回且 SHA-256 一致才能写 p1。最后一次 flush 后立即撤销写窗口，仍保持同一维护连接的稳定身份和能力证明，以便读回及最终核对。一次子进程最多接受一次写入批次，恢复请另开实例。成功后停止在维护环境，不重启、不执行启动验证。

### 原备份恢复请求

请勿启动写入不完整的系统。新建 R4 实例，使用相同原始端口和产品授权、同一板卡和 eMMC。允许新启动 ID。先复核 `target["backups"]` 中对应记录、状态和 `journal.touched`。不要用别的备份代替。p3 内容若已改变、缺少原备份、摘要不符或身份不匹配，立即停止。

```python
from a1_ram import connect, request_restore

with connect(new_bridge, port=port, product=product) as (mcp, target):
    result, verify = request_restore(mcp, target, backup_id, progress=status)
    print(verify["job_id"], verify["verified"], result["p3_after"])
```

恢复复核原始文件、分区、设备和 p3，全套复核完成后再次独立弹窗。只恢复原日志已触及的 p2 或 p2、p1。必须保留原来的维护环境和数据，否则恢复可能因身份或 p3 变化而被拒绝。绝不自动恢复或重复提交。

## MCP 状态与文件

- `linux-ram` 仅列出 R3 的 7 个工具和 `lynx_write`、`lynx_restore`、`lynx_verify`。其中 `lynx_detect` 在 Linux 配对模式下拒绝扫描。具体权限以 `lynx_inspect.read_only`、`capabilities` 以及后续授权复核为准。只读代理仍会列出工具，拒绝所有写入和恢复请求。
- 计划、备份、写入和恢复返回任务编号。轮询 `lynx_job(job_id=...)`，进行中为 `RUNNING`，待批准为 `AWAITING_CONFIRMATION`。单次桥接超时 30 秒，镜像解析、系统备份及读回任务没有 300 秒总时限。会话、预览、可写备份的空闲有效期分别从各阶段完成后计 300 秒。写入和恢复各自有独立的 300 秒确认窗口。记录 `awaiting_since`、`expires_at`、`approved_at`、`approval_wait_ms` 和各阶段日志。请保持父进程和管道存活至终态。进度回调必须快速返回且不能抛出异常。
- `lynx_partition_cancel(id=...)` 释放空闲会话或请求终止任务。写入中断可能需要恢复。任务失败查看 `UIError.ui` 中的状态码，勿转储未脱敏的完整对象。遇到 `NEEDS_RECOVERY`、`INTERRUPTED` 或断线须先复核日志。新实例可按原 job_id 查询持久化任务。
- 仅在 `SUCCEEDED`、`result.record.journal.status` 为 `UPDATED` 或 `RESTORED`、`result.p3_before == result.p3_after` 且 `lynx_verify(job_id=..., scope="all")` 的 5 项均匹配后判为成功。该工具读取这次执行中的全量校验记录，不会另开第二次扫描。
- 正常 R4 RAM 备份位置为 `%LOCALAPPDATA%\com.dshanpi.lynximager.a1-ram-r4\a1-partition-backups\<backup_id>\`，实际路径以 `lynx_inspect.backup_directory` 为准。将 `original.bin`、`backup.json`、`state.json`、块日志及同级 `jobs` 保留在原路径。每次系统副本 2176 MiB，覆盖引导区、p1、间隙、p2，包括 p2 可写配置层，含私密数据。p3 的 60,255,371,264 字节只计算摘要，不提供内容备份。预留镜像暂存和所有保留备份的空间。临时 WebView2 配置退出时清理，系统副本和任务日志保留。
- 用户数据不得随 ZIP 传播。ZIP 只含主机程序、测试脚本、说明及必要运行库。板端代理、信任链、串口配对和外部备份由 RK 侧管理。不要使用原厂 Loader 或整盘功能替代该链路。

## 离线验证

```powershell
python -B .\ui_test_r3.py .\lynx-imager-ui-r4.exe
python -B .\linux_ro_test.py
python -B .\linux_ram_test.py
```

上述测试使用空白配置或内存数据，不连接板子。仓库内可在 VS 开发 PowerShell 中运行 `scripts/build-a1-ui-test.ps1 -RamMaintenance -OutputDirectory <新目录>` 构建。省略开关只构建 R3。Rust 测试 `r4_scoped_update_interruption_and_cold_restore` 使用 `LYNX_A1_FIXTURE` 下的公开签名候选和新建临时文件。`full_size_data_hash` 独立检查与实板相同长度的合成 p3。两者均为显式运行的 ignored 测试。
