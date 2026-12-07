---
name: enter-flash-mode
version: 1.0.0
domain: linux
systems: [linux, buildroot, tina, uboot, rt-thread, rom]
category: firmware/download-mode
chip-vendors: [rockchip, allwinner, nxp, st, kendryte]
required-tools: []
description: Identify the correct USB download mode for a LYNX target, decide whether its current UART console can enter that mode, and verify the bound USB device before flashing.
---
# 进入开发板烧录模式

在 LYNX 烧录 MCP 完成握手后，调用 `lynx_boot_mode_guide`，用 `platform` 读取对应平台步骤。

| 芯片或写入路线 | platform | 指南 |
| --- | --- | --- |
| RK3576、RK356x、RK358x 等瑞芯微 | `rockchip` | [Maskrom / Loader](references/rockchip.md) |
| T113、V861 等全志 | `allwinner` | [FEL / FES](references/allwinner.md) |
| i.MX6ULL、i.MX8、i.MX9 | `nxp` | [USB SDP / UUU](references/nxp.md) |
| STM32MP1、STM32MP157 | `st` | [USB DFU / ROM UART](references/st.md) |
| K230、K230D | `kendryte` | [K230 USB Boot](references/kendryte.md) |

1. 用 `lynx_ports` 查看产品配置和固定接线。共用型号配置时，用 `lynx_detect({product})` 枚举在线设备，按本次指定的 USB 位置选择一台。同型号有多台在线且目标未指定时，先请操作者选择。
2. 没有检测到下载设备时，用板型资料确认 UART 接线、电平和波特率。观察当前串口提示符，区分正常 shell、U-Boot、登录和首次设置。登录或密码提示、空白输出和旧启动日志均不能证明有可发送命令的 shell。
3. 烧录 MCP 的本工具只返回文档。只有连接到对应的板卡工作台 MCP、`tools/list` 确实列出板卡专用切换工具，并满足该工具的板卡绑定和确认条件时，才可按指南自动切换。否则由操作者按对应板型手册操作 UART 或板上按键。切换模式会中断板上正在运行的系统，应只操作这次任务的目标板。
4. 模式切换后重新检测。配置显示 `deviceFlashGranted` 且所选设备显示 `modelVerified` 时，在用户授权烧录后，将本次返回的完整 `target` 和 `product` 传给 `lynx_flash`，用 `lynx_job` 查询进度。使用已有固定接线授权时，可继续按 `port` 检测和提交。

TF / SD 读卡器直接写卡走读卡器路线。不需要让芯片进入下载模式，设备识别针对读卡器中的目标介质。
