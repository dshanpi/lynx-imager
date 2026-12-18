# 用 MCP 更换调试串口

## 在桌面端授权

使用包含本次改动的正式桌面版。打开 **端口管理 → 管理 → 设置 Agent 权限**，勾选 **允许 Agent 修改串口** 并保存。取消勾选并保存即可撤销。每个烧录端口独立授权，新建端口和旧配置都默认关闭。停用端口会暂停改绑。

这个权限允许已通过该实例 MCP 鉴权的客户端枚举本机串口，并修改该端口当前配置下指定调试板的串口。开启局域网访问后，已鉴权的局域网客户端也适用。无需打开烧录、更换配置或电源控制权限。客户端不能自行授权。

在 **MCP 接口** 启动本机服务。客户端沿用已有的 Streamable HTTP 地址和 Bearer 鉴权。请通过 `tools/list` 检查两个新工具是否存在。旧版运行实例没有这两个工具。R3 至 R6 独立维护实例保持原有工具白名单和配对要求。

## 调用顺序

下方名称和串口仅为示例。先调用 `lynx_ports({})`，从 `ports` 取真实键名。检查 `enabled`、`agentSerial`、`physical` 和 `selected`，在 `boards[selected]` 中核对调试板的 `id`、名称及已保存的 `serial`。同名板也要用 ID 区分。任务忙时仍可查保存值，串口状态可能为 `unknown`。

### 1. 枚举并读取指定板子的绑定

向 `lynx_serial_ports` 传入以下形式的参数。

```json
{"port":"A","product":"RK3576 · eMMC","board":"<调试板 id>"}
```

返回 `target`、`physical`、`boardName`、`bindingId`、`serial` 和 `candidates`。无原绑定时 `serial` 为 null，仍需保留 `bindingId`。原绑定离线时可以换成在线设备。

从候选列表中核对 `port`、`vid`、`pid`、`interfaceNumber`、`description`，取唯一目标的 `deviceId`。跳过 `ambiguous`、`boundElsewhere` 或 `openInLynx` 为真的候选。新工具不返回设备原始序列号。设备描述仅供识别，不能据此自动批准接线。

### 2. 预检或提交

将上一步的原始快照用于 `lynx_bind_serial`。建议先用 `checkOnly: true` 进行无副作用预检。确认目标和原绑定符合预期后，用同一份参数将 `checkOnly` 改为 false 提交。直接使用 MCP 时省略此字段也会提交。

```json
{
  "target": {"port":"A","product":"RK3576 · eMMC","board":"<调试板 id>"},
  "physical": "<上一步的 physical>",
  "expectedBindingId": "<上一步的 bindingId>",
  "serial": "COM17",
  "deviceId": "<候选 COM17 的 deviceId>",
  "checkOnly": true
}
```

每次请求都重新枚举，并在正式端口锁内复核权限、物理路径、当前产品、板 ID、旧绑定和候选设备身份。通过后调用桌面端 `station_bind_serial` 共用的 `serial_binding::save_binding`。只改目标板的串口，不变更烧录目标、选中配置、其他板、电源或授权。此接口不支持解绑、手填设备身份或下发串口命令。

结果中的 `serial` 和 `bindingId` 来自当前已保存配置。`previousSerial` 为原串口名或 null，`candidate` 表示候选状态。`wouldChange` 表示提交前两者是否不同，`changed` 表示本次是否实际改动。预检和重复绑定相同设备时 `changed` 为 false。可再次调用 `lynx_ports` 或 `lynx_serial_ports` 独立复核。

所有验证均为 `enumeration_only`。只检查操作系统枚举结果与绑定身份，不打开串口，不收发字符，不改变 DTR/RTS。不能由此判断其他软件是否独占串口、板子是否回显或串口线实际连到哪块板。没有唯一序列号的同型设备可能无法区分。A1 配对、设备身份及升级授权仍须走独立校验。

## 本机 Python 联调

将仓库 `scripts` 目录加入 Python 导入路径，使用 `lynx_station_serial.py` 和同目录的 `lynx_ui_test.py`。客户端只连接已经运行的本机正式实例，只允许这三个工具。调用方在内存中传入地址和原令牌，不要将令牌放入命令行、文件或日志。

```python
from lynx_station_serial import StationSerial

def check_or_save(endpoint, token, port, product, board_id, old_port, new_port, *, save=False):
    with StationSerial(endpoint, token) as agent:
        port_info = agent.ports()[port]
        if not (port_info["enabled"] and port_info["agentSerial"]
                and port_info["selected"] == product):
            raise RuntimeError("核对端口、配置和串口权限")
        view = agent.inspect(port=port, product=product, board=board_id)
        if view["physical"] != port_info["physical"]:
            raise RuntimeError("烧录端口已变化")
        checked = agent.bind(view, expected=old_port, serial=new_port)
        if not save or not checked["wouldChange"]:
            return checked
        result = agent.bind(view, expected=old_port, serial=new_port, save=True)
        latest = agent.inspect(port=port, product=product, board=board_id)
        if latest["bindingId"] != result["bindingId"] or latest["serial"]["port"] != new_port:
            raise RuntimeError("保存后绑定已变化，请重新核对")
        return result
```

首次绑定时 `old_port=None`，改绑时必须传入预期的旧串口名。Python 封装默认预检，仅在显式传入 `save=True` 时保存。超时或响应丢失时先重新查询，避免自动重复提交。

## 拒绝原因与排查

| 错误码 | 处理方式 |
| --- | --- |
| `SERIAL_TOOLS_UNAVAILABLE` | 本机 Python 客户端连接到了旧服务或独立维护实例。检查正式桌面版本和地址。 |
| `SERIAL_DENIED` | 在桌面端检查端口是否启用并已授权修改串口。 |
| `SERIAL_TARGET` / `SERIAL_STALE` | 重新核对物理口、当前配置、板 ID 和旧串口。不要自动改用另一块板。 |
| `SERIAL_BUSY` / `HARDWARE_TASK_ACTIVE` | 等待硬件任务、批次或串口占用结束。Windows 正式提交还需取得独立 RAM 维护实例的互斥锁，预检不会取得该锁。 |
| `SERIAL_CONFLICT` | 目标已分配给其他板。停用的端口和其他配置中的绑定也保留。 |
| `SERIAL_OFFLINE` / `SERIAL_DEVICE_CHANGED` / `SERIAL_AMBIGUOUS` | 设备离线、身份发生变化或同名候选不唯一。核对接线后重新枚举。 |
| `SERIAL_STOPPED` / `SERIAL_SCAN` / `SERIAL_SAVE` | 分别检查服务状态、系统枚举结果或本地保存错误。 |

正式提交写入本机审计事件 `serial.binding`，按应用现有机制尽力记录。成功时记录目标板及改绑前后的端口名，失败时记录错误码。审计写入失败不回滚已保存的配置。
