# 嘉楠 Kendryte K230 / K230D USB Boot

- **支持该升级命令的 RT-Thread 固件**。板卡工作台的 `lynx_k230_enter_upgrade_mode` 使用目标板已绑定的串口句柄。流程是发送 Ctrl+C，等待新的 `msh />`，发送一次 `reboot_to_upgrade` 并带 CRLF，然后释放串口并等待原物理口枚举 K230 USB Boot。该流程来源于 LYNX 内置配方。只有兼容固件的 MSH 才适用，Linux shell、MicroPython REPL 和其他固件提示符走板型手册。
- **没有兼容提示符**。按嘉楠或板厂手册使用 BOOT 键和板卡 USB 下载口。官方 RTOS 指南的示例是按住 BOOT、接 USB 并上电。不同 CanMV 板的启动方式和介质配置需要按各自手册核对。[嘉楠 K230 官方烧录指南](https://www.kendryte.com/k230_rtos/en/main/userguide/how_to_flash.html)

继续烧录前，在原 USB 接口确认出现 K230 USB Boot Device。仅看到 UART 或 CanMV IDE 的串行连接时，先完成下载模式切换。
