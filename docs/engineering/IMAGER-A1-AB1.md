# LYNX AB1 工程版对接协议 v1

LYNX 提供 Windows x64 独立程序 `lynx-ab1.exe` 和同目录的 `lynx_ab1.py`。RK 侧持有真实串口授权、身份配对及传输，向 Python 客户端提供下列三个同步方法。LYNX 不自动导入或执行板端脚本，不打开串口，不接收密码或令牌。

## 启动与验收

在解压目录用 PowerShell 离线检查文件。程序向标准输出返回一行 JSON，失败返回非零退出码和 `error`。单独的 EXE 只读本地文件和标准输入，无硬件命令。

```powershell
$pkg = 'F:/RK/A1-P14-20261217/firmware/dshanpi-a1.a1up'
.\lynx-ab1.exe inspect $pkg
# 以下两行接收来自配对后端的状态快照。只供离线诊断，不构成授权或可提交计划。
Get-Content -Raw -Encoding utf8 status.json | .\lynx-ab1.exe status
Get-Content -Raw -Encoding utf8 status.json | .\lynx-ab1.exe plan $pkg
```

实际联调由已获授权的 RK 会话执行。在 P14 工程目录，把解压目录作为 `a1_bridge.py` 的 `--lynx` 参数，保持 EXE 和 Python 模块在同一目录。后端、配对信息、单次授权与升级包均由 RK 侧独立保管。LYNX 压缩包不包含这些内容。

```powershell
# $pairPath 是 RK 侧已有的配对记录路径，$lynxDir 为解压目录。
python -B .\a1_bridge.py $pairPath --lynx $lynxDir
python -B .\a1_bridge.py $pairPath --lynx $lynxDir --package $pkg
```

第一行只查状态。第二行会把升级包暂存到板端并验签，不提交升级。只有本次 AB1 升级获得单独授权后，才可由 RK 侧在第二行追加 `--apply-once $grantPath`，在同一实例内重新验签并提交。请勿自动重试或并发运行。后端拥有物理连接和最终授权校验权，勿将不受信任的 Python 对象或来源不明的模块当作后端。

## Python API

```python
from lynx_ab1 import AB1
client = AB1(bridge)                 # 传入已配对的后端对象，生命周期由 RK 管理
status = client.status()             # 调用 bridge.status()
local = client.inspect(path)         # 只验本地 .a1up 签名和内容
plan = client.plan(path)             # status → 本地验签 → bridge.verify → status
# 仅在获得本次 AB1 升级授权后执行，绝不能使用旧单槽的授权
result = client.apply(path, plan)    # 重新核对快照与本地包，再调用一次 bridge.apply
# 断线后重新配对再调用 client.status()，禁止自动重发 apply
verification = AB1(repaired_bridge).outcome(plan)  # 重新连接后只查询槽位与健康状态
```

每次 `plan` 都会作废前一个计划。板端验签并复核状态后，计划在当前实例内有效 15 分钟，任意提交尝试都会消费计划。调用后端 `apply` 后只能查询，收到 `AB1_APPLY_UNKNOWN` 时也要先查状态。后端异常不会原样输出。应以配对后端的本地诊断为准。

| 状态 | 含义 |
| --- | --- |
| `B B -1` 且健康、数据就绪、配对有效 | 当前与已确认均为 B，目标是 A 的 p2 和 2112 MiB 引导区 |
| `A A -1` 且满足相同条件 | 目标是 B 的 p4 和 2144 MiB 引导区 |
| `B B 0` 或 `A A 1` | 已安排一次试启动，禁止再提交 |
| `A B -1` 或 `B A -1` | 当前槽尚未确认，等待板端健康检查 |
| `slot_confirmed` | 启动 ID 已变化，目标槽已确认，健康且数据就绪。还要独立核对运行版本、应用和用户数据 |
| `original_slot_or_fallback` | 新启动仍在原槽，需结合板端日志区分未切换和回退 |

本版本只识别 122142720 个 512 字节扇区的 A1 eMMC，校验四个 MBR 项及 sysfs 边界。板端保留原有 MBR、共用 p1 选择器、当前槽和 p3 数据卷，写入备用根分区及对应引导区，并更新专用试启动标志。升级脚本会在卸载数据卷前将配置备份写入 p3 的 `.system-backup`。保护的是原有数据和分区边界，不能据此断言整卷逐字节不变。旧的整盘烧录入口不适用于此设备。独立工具不会接管已安装的其他版本。

## bridge.status() 返回 dict

```json
{
  "board":"100ask,dshanpi-a1","chip":"RK3576","serial":"COM117","baud":1500000,
  "device":"mmcblk0","sector_size":512,"sectors":122142720,
  "cid_sha256":"<64位小写十六进制>","boot_id":"<Linux boot_id>",
  "mbr_hex":"<扇区0原始512字节的1024位十六进制>",
  "partitions":{"p1":[65536,131072],"p2":[262144,2031616],"p3":[4456448,117686272],"p4":[2293760,2031616]},
  "status":"B B -1","health":"healthy","data_ready":true,"authorized":true
}
```

`partitions` 用 sysfs 实测的起始扇区和长度。status 为 `/usr/libexec/a1-fw status` 单行，health 为 `/tmp/ab-health`，data_ready 为 `a1-data ready` 成功与否。authorized 来自后端真实授权和配对校验，不允许写死为 true。cid_sha256 取 sysfs CID 去掉前后空白、转小写后 ASCII 的 SHA-256，勿传原值。可选 `data_uuid_sha256` 为数据卷 UUID 同法摘要，建议提供。无需传账号、配置、网络信息或日志。

## bridge.verify(path, expected) 返回 dict

path 是本地 .a1up 绝对路径字符串。expected 是下方扁平 dict。核对配对和目标，安全传输至板端暂存区，核对整包哈希并执行板端 `/usr/libexec/a1-fw verify /tmp/a1-upgrade/candidate.a1up`。不得刷写或切槽。返回实际测得的 `{"payload":"<板端 verify 输出的首字段>","version":"<板端 verify 输出的版本>","sha256":"<板端暂存文件整包哈希>"}`。

## bridge.apply(expected) 返回 dict

expected 字段与 verify 相同。请在同一配对下、提交前复核 CID、启动 ID、状态、布局和文件，确认本次升级授权，锁定候选包，唯一提交入口为板载 `a1-upgrade apply <payload>`，使用签名载荷摘要。该命令自带一次试启动。不得另行直写、切换或重启。成功交接只返回 `{"accepted":true}`，失败抛出异常。连接中断或结果不明时禁止重试，重新读取状态。LYNX 不把交接成功视为升级已完成。

两处 expected 的字段如下。

```json
{"serial":"COM117","baud":1500000,"cid_sha256":"...","boot_id":"...","mbr_sha256":"...","current":"B","confirmed":"B","target":"A","sha256":"...","payload":"...","version":"...","size":139431936}
```

提供了数据卷摘要时 expected 也包含 `data_uuid_sha256`。LYNX 不提供单独写盘、整盘、旧 p1/p2、切槽、提交或重启命令。板端保留原有工程签名、写后回读、自检和失败回退逻辑。

## 离线回归

在仓库根目录用 Windows x64 Rust MSVC 和 Python 3.11 以上运行。请将 `$lynxDir` 设为一个新建的空构建目录。用签名固件作为只读输入，测试通过模拟后端完成，不运行板端程序。

```powershell
cargo build --offline --locked --release --manifest-path tools/lynx-ab1/Cargo.toml --target-dir "$lynxDir/build"
Copy-Item "$lynxDir/build/release/lynx-ab1.exe",scripts/lynx_ab1.py -Destination $lynxDir
python -B tests/imager/ab1_test.py $lynxDir $pkg
```
