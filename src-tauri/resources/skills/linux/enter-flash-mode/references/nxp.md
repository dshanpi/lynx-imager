# 恩智浦 i.MX USB Serial Download

LYNX 的 NXP 下载路线使用 UUU。对 i.MX6ULL、i.MX8、i.MX9，按实际板卡的 Boot Mode 拨码或下载键说明选 USB Serial Download，再按手册断电上电或复位。数据线接板上的 USB OTG/下载口。这里的 Serial Download 是 Boot ROM 下载机制，调试 UART 可以并行观察引导日志。是否有可从 UART 控制台触发的重启命令由板卡与固件决定。[NXP UUU](https://github.com/nxp-imx/mfgtools) · [i.MX Linux 用户指南](https://www.nxp.com/docs/en/user-guide/IMXLUG.pdf)

已知示例是 NXP i.MX6ULL EVK，SW602 D1 为 OFF、D2 为 ON 时选择 USB Serial Download。仅限该 EVK 的开关定义，其他 i.MX 板必须查各自硬件资料。进入后通过 `uuu -lsusb` 或 `lynx_detect` 核对绑定下载设备。Boot ROM、SPL 和后续 Fastboot 可能分别枚举，阶段变化要与当前烧录配方一致。[i.MX6ULL EVK 下载说明](https://community.nxp.com/pwmxy87654/attachments/pwmxy87654/Wifi-Bluetooth%40tkb/12/1/WiFi_BT_Integretion-%2888W8801-To-iMX6ULL-EVK-L5.4.70_2.3.0%29.pdf)
