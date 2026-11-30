# 全志 FEL / FES

- **厂商 Linux shell**。仅在本固件明确支持 `reboot efex` 且能确认当前提示符为已绑定的 shell 时使用该方式。板卡工作台的 `lynx_allwinner_enter_fel` 有固定的 `serial_shell_reboot_efex` 配方。不能把此命令套用到所有 Tina、Buildroot 或主线镜像。
- **厂商 U-Boot**。板型文档或 `help efex` 确认支持后，按启动提示中断倒计时，等待新的 `=>` 提示符，再执行 `efex`。板卡工作台的 `uboot_serial_efex` 配方使用已绑定串口与已配置的板卡电源控制。电源控制用于重新上电，板上的 FEL 键按其硬件设计使用。
- **没有可用提示符**。按板卡手册操作 FEL、Recovery 或 UBOOT 键。DshanPI T113s3-Pro 接好 OTG 后，按住 FEL，按一下 RESET，再松开 FEL。V861 按键、串口参数和固件命令取决于具体板型和镜像，只有芯片名称时先核对手册。[T113s3-Pro 烧录说明](https://dshanpi.100ask.net/en/docs/T113s3-Pro/part1/03-1_FlashSystem/) · [sunxi-tools 的 FEL 说明](https://github.com/linux-sunxi/sunxi-tools)

FEL 常见 USB ID 为 `1f3a:efe8`，不能用通用 VID:PID 区分同族板型。先在 LYNX/OpenixCLI 上核对物理口与板卡身份。FES 是匹配的厂商 RAM 引导加载后可出现的阶段。
