# A1 Linux 只读联调接口（R3 Linux RO）

仅限受信的 RK 父进程，不能用文件或缓存替代在线设备。父进程持有 COM114 和一条临时、已认证、禁止自动重连的板端连接。LYNX 不打开串口，不控制重启，不保存板端凭据。控制接口和 R3 相同，新增显式的只读数据通道。普通 R3 和默认产品构建不受影响。

```python
from lynx_ui_test import LynxUI

# bridge 由 RK 侧实现。每个实例仅接受一块板和一条独占连接。
with LynxUI(authorized=True, linux_ro=bridge) as ui:
    ui.ready()
    ports = ui.open_mcp()["ports"]
    ui.start_mcp()
    with ui.connect() as mcp:
        # 用已核对的原始端口名、产品名，禁止默认选第一条。
        result = mcp.call("lynx_inspect", port=port, product=product,
                          storage="emmc-user", transport="linux-ro")
        # 仅在 inspect 成功并报告 Linux 只读后，继续原有 plan / backup / job 流程。
        # 退出前取消未消费的 session_id 或 plan_id。
    ui.stop_mcp()
```

## 父进程对象约定

- `attest(challenge: str) -> dict`。challenge 为 LYNX 生成的新随机小写十六进制字符串。需可重复调用，返回下列完整字典。由父进程在 COM114 独立核对型号、启动 ID、CID 和 MBR，校验受限 SSH 或 TLS 对端及本次配对，确认原板唯一。对端需在本次实时响应中回送挑战。父进程须在交给 LYNX 前核对串口侧与传输侧的证据一致，禁止直接填入预设值。
- `read_at(offset: int, length: int) -> bytes`。单位字节，512 对齐，每次请求 512 字节至 1 MiB，绝对偏移。只读 /dev/mmcblk0 的用户区，必须完整返回。父进程须逐帧核对对端身份、顺序、偏移、长度和完整性。连接中断、设备或只读状态变化、超时或任何异常直接抛错。禁止重连、补零、改读快照。板端只允许固定设备上的只读区间请求，不接受路径、脚本或命令。
- `close() -> None`。关闭本次通道，释放资源，需可重复调用。父进程为每次调用设置超时。不要打印凭据或数据帧。

```json
{
  "challenge": "<本次挑战>",
  "board": "DshanPi-A1",
  "chip": "RK3576",
  "serial_port": "COM114",
  "boot_id": "<Linux boot_id UUID>",
  "cid_sha256": "<去掉换行并转小写的 CID 文本的 SHA-256>",
  "mbr_sha256": "<第一个 512 字节的 SHA-256>",
  "device": "/dev/mmcblk0",
  "sector_size": 512,
  "sectors": 122142720,
  "read_only": true,
  "no_rw_mounts": true,
  "p3_unmounted": true,
  "no_swap": true
}
```

两个摘要均为 64 个小写十六进制字符。只读必须在板端内核块层生效，覆盖所有子分区。禁止可写挂载、交换和 p3 挂载。允许只读根文件系统。父进程必须在每次读取期间维持这些条件，不能只在开始时检查。板端服务须独占、限时、限来源、无通用 shell 和写入能力。

不调用 USB 的 lynx_detect。该链路不把 Linux 报为 Loader，USB 8 只用于匹配原有授权记录。物理身份的在线证明由受信 RK 父进程通过 COM114 配对承担。工具本身不能证明受信父进程提供的证明来源，不得对未核验数据作实板成功声明。

## 可调用的完整示例

将新便携目录排在 Python 模块搜索路径首位，确保没有加载旧版同名模块。由持有本次配对的父进程调用，不能直接双击 exe。示例不输出任何设备数据或凭据。

```python
from a1_linux_backup import backup

report = backup(
    bridge, port=port, product=product,
    image=r"F:\RK\A1-25.12.6\firmware\dshanpi-a1-25.12.6-docker-test.img.gz",
    preview_only=False,
)
directory = report["backup"]["backup_directory"]
backup_id = report["backup"]["backup_id"]
p3_sha256 = report["backup"]["p3_sha256"]
```

只做预览传 `preview_only=True`，此时返回 `inspect` 和 `plan` 并释放会话。每次调用 `backup()` 都独立启动一次 R3，结束时关闭 bridge。要在一次连接上执行两步，请直接用默认值 False。可传 `progress=callback` 在内存获取当前任务，关注 `status`、`stage`、`done_bytes`、`total_bytes`。有异常时检查 `UIError.ui` 或手动调用时的 `ui.linux_ro_error`，不要记录整个回复或错误对象。

手动调用时取 `json.loads(reply["content"][0]["text"])`，先排除 `reply.get("isError")`。要求 inspect 返回 `mode="Linux"`、`transport="linux-ro"`、`read_only=true`、`capabilities.read_lba=null`。核对 `pairing` 和真实板端身份。按以下顺序调用。

1. `lynx_plan(session_id=inspect["session_id"], image=镜像绝对路径, mode="preserve_data", partitions=["p2","p1"])`。镜像需带有相邻的已签名清单。预览列出的写入范围只作展示。
2. 每秒调用 `lynx_job(job_id=任务号)`，等到 `status="SUCCEEDED"` 后才使用 `result.plan_id`。
3. `lynx_backup(plan_id=计划号)`，按同样方式等待完成。校验 `result.p3_sha256 == result.record.backup.hashes.p3` 和 `result.p3 == "hash_only"`。如需独立导出，需重新 inspect，传 `session_id` 和 `partition=1` 或 `2`。Linux 通道拒绝 p3 导出。
4. 空闲的 session 或 plan 在 300 秒后过期。提前结束时调用 `lynx_partition_cancel(id=会话号或计划号)`。运行中的任务可按 job_id 取消。完成后停止 MCP 和退出实例。

### 时间和存储

- 单个板端请求和整帧回复须在 30 秒内完成。512 KiB 连续块使用二进制管道，分区头等短请求仅 512 或 2048 字节。持续读取时每 10 秒重新核对原授权和配对，另在开始、阶段切换和发布备份前核对。父进程不得因多次 attest 重开连接。预览校验镜像及本地回读期间可能没有板端流量，需允许空闲。运行任务无 60 分钟总时限，板端连接和凭据的有效期应覆盖全程。
- 备份以 `inspect.backup_directory` 为准。Windows 默认目录为 `%LOCALAPPDATA%\com.dshanpi.lynximager.a1-ui-test\a1-partition-backups\<backup_id>\`，独立于 WebView 临时目录。建议预留 5 GiB 以上。退出后保留 `original.bin`、`backup.json`、`state.json`。请将其视为含用户配置的私密数据。本版没有恢复或写入能力。
- `original.bin` 为 LBA [0,4456448) 的 2176 MiB 原始系统数据，含引导、p1、间隙、p2。p3 为 [4456448,122142720)，完整计算 117686272 个扇区的 SHA-256，不将内容保存到文件。只有文件回读、数据摘要和最终身份检查都通过才发布备份目录。中断留下的 pending 目录不能当作有效备份。
- SDK 使用两条额外的匿名管道。只有 `attest` 和 `read` 两种请求，单调序号、绝对偏移、读取长度及每块摘要均须匹配。任意传输错误使数据连接失效。SDK 负责管道协议，板端只需实现父进程对象约定。原 R3 的空白模式、默认 RockUSB 模式、私有控制管道和 MCP 鉴权不变。
- Windows 的 Edge 或 BITS 有时会在子进程正常退出后继续占用临时文件。若多次清理后仍被占用，`ui.cleanup_warning` 和示例结果的 `cleanup_warning` 会返回 `UI_PROFILE_CLEANUP_FAILED`，且不覆盖原任务结果。请依据任务状态、备份目录和摘要判断是否成功。此警告不表示备份被删除，不需要因此重复执行备份。
