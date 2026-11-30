# STM32MP1 USB DFU

LYNX 的 STM32MP1 路线使用 USB DFU/DfuSe。根据实际板型设置 BOOT 拨码，再复位或重新上电。STM32MP157x-DK2 的已知例子是 SW1 的两个开关都拨到 OFF，主机数据线接 CN7/USB_OTG，再按复位。完成后按手册恢复正常启动拨码。其他 STM32MP1 板型应使用其专用开关表。[STM32MP157x-DK2 官方入门](https://wiki.st.com/stm32mpu/wiki/Getting_started/STM32MP1_boards/STM32MP157x-DK2/Let%27s_start/Populate_the_target_and_boot_the_image)

STM32MP1 的 ROM 也可在指定 UART 上进行 serial boot，需要受支持的引脚、引导文件和 STM32CubeProgrammer UART 流程。LYNX 的 DFU 配方使用 USB，检测不到 ROM UART 路线是正常情况。若板子提供 U-Boot 软件 DFU，仍要用 `dfu-util --list` 或 LYNX 核对实际 USB 端口及目标 Alternate 与镜像配方相符。不要把 ST-LINK 调试口或调试 COM 口当成目标 USB DFU 口。[ST ROM code 说明](https://wiki.st.com/stm32mpu/wiki/STM32_MPU_ROM_code_overview) · [ST ROM UART 烧录说明](https://wiki.st.com/stm32mpu/wiki/How_to_use_UART_as_serial_boot_device_with_STM32CubeProgrammer)
