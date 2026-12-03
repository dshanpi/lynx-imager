#[cfg(windows)]
pub mod commands;
#[cfg(not(windows))]
#[path = "commands_stub.rs"]
pub mod commands;
pub mod device_notifier;

use std::collections::HashMap;
use std::sync::Mutex;

/// WCH GPIO enable, output direction and level for just the selected relay(s).
pub(super) fn relay_output(mask: u8, high: bool) -> (u8, u8, u8) {
    (mask, mask, if high { mask } else { 0 })
}

#[cfg(test)]
mod relay_tests {
    #[test]
    fn commands_for_one_relay_preserve_the_other_three() {
        let mut levels = 0xa0;
        for (mask, high, expected) in [(0x10, true, 0xb0), (0x20, false, 0x90), (0x50, true, 0xd0)]
        {
            let (enable, direction, data) = super::relay_output(mask, high);
            assert_eq!((enable, direction), (mask, mask));
            levels = (levels & !enable) | (data & enable);
            assert_eq!(levels, expected);
        }
    }
}

/// 设备打开状态：index → 引用计数。
///
/// 用引用计数而非单纯的"是否打开"列表，是为了支持前端工具与 Python 脚本（经 HTTP 服务）
/// 共享同一物理设备：同一 index 可被多次 open（计数 +1），close 时计数 -1，归零才真正调
/// DLL 的 `CH347CloseDevice`。否则会出现：
///   1. 设备已被前端打开，脚本再 open → 对已打开设备重复调 DLL open → 破坏 DLL 内部状态
///   2. 脚本结束 close → 把前端还在用的设备关掉 → 后续扫描操作命中"半死"状态 → DLL 崩溃闪退
pub struct Ch347State {
    #[cfg(not(windows))]
    pub open_count: Mutex<HashMap<u32, u32>>,
    #[cfg(windows)]
    open_devices: Mutex<HashMap<u32, commands::OpenDevice>>,
    /// Serialize multi-step hardware transactions on the shared command pipe.
    #[allow(dead_code)]
    pub io_lock: Mutex<()>,
}

impl Ch347State {
    pub fn new() -> Self {
        Self {
            #[cfg(not(windows))]
            open_count: Mutex::new(HashMap::new()),
            #[cfg(windows)]
            open_devices: Mutex::new(HashMap::new()),
            io_lock: Mutex::new(()),
        }
    }
}
