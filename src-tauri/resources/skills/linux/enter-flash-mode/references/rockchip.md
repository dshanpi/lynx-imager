# 瑞芯微 RockUSB

- **可用 Linux shell**。已经确认是目标板的受控 shell，且镜像提供支持 reboot reason 的 `reboot` 时，板卡工作台可使用 `lynx_rockchip_enter_loader`。它发送固定的 `reboot loader`，并在绑定 USB 口确认 Loader。BusyBox 的普通 `reboot` 可能忽略 `loader` 参数。操作者使用 systemd 发行版时，只有在内核和启动链支持 `loader` 原因的前提下，才可在已授权的 shell 使用 `systemctl reboot --reboot-argument=loader`。[systemd 命令说明](https://www.freedesktop.org/software/systemd/man/latest/systemctl.html) · [Rockchip U-Boot](https://github.com/rockchip-linux/u-boot/blob/next-dev/arch/arm/mach-rockchip/boot_mode.c)
- **可用 U-Boot**。按当前启动提示中断自动启动，在该板手册或 `help download` 确认支持后，由操作者在 U-Boot 控制台输入 `download`。这是 U-Boot 的 RockUSB 路线，通常枚举为 Loader。[Rockchip U-Boot](https://github.com/rockchip-linux/u-boot/blob/next-dev/arch/arm/mach-rockchip/boot_mode.c)
- **DshanPI-A1（RK3576）**。调试串口默认 1500000 波特率。本地 COM 号由接线决定。停在 Armbian 首次设置，例如 `Create root password` 或 `Repeat root password`，应改走物理方式。数据线接开发板 USB OTG 口，按住 MASKROM 上电，约 2–3 秒后松开。其他瑞芯微板型应查各自按键和上电时序。[DshanPI-A1 串口说明](https://wiki.dshanpi.org/en/docs/DshanPi-A1/SystemDev/SerialTerminal/) · [DshanPI-A1 下载模式](https://wiki.dshanpi.org/docs/DshanPi-A1/SystemDev/BurnArmBianOS/)

在烧录主机确认 `openrockcli scan` 或 `lynx_detect` 匹配原 USB 位置。OpenRockCLI 能区分 Boot ROM 的 Maskrom 和由引导程序提供的 Loader。DshanPI-A1 的 RK3576 下载设备可见 `2207:350e`。USB 口相同并不能证明芯片型号或 RAM Loader 兼容。
