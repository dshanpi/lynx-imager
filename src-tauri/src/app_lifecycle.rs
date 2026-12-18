use crate::adb::commands::AdbState;
use crate::{
    adb, auth, ch347, cloud_sync, diagnostics, gateway, hardware_monitor, hardware_safety,
    learning, mcu, records, serial, supervisor, task_bar, tcp, workbench,
};
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager};

pub fn manage_runtime_state(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
    builder
        .manage(crate::imager_ab1::Ab1State::default())
        .manage(AdbState(Default::default()))
        .manage(Arc::new(adb::transfer::AdbTransferState::default()))
        .manage(crate::flash::mass::MassProductionState::new())
        // CH347 / serial state is process-wide and shared by native tools.
        .manage(Arc::new(ch347::Ch347State::new()))
        .manage(Arc::new(serial::SerialState::new()))
        .manage(tcp::TcpState::new())
        .manage(hardware_safety::HardwareSafetyState::default())
        .manage(Mutex::new(HardwareClose::Idle))
        .manage(Arc::new(hardware_monitor::HardwareMonitorState::default()))
        .manage(mcu::McuState::default())
        .manage(mcu::mcp::McuMcpGatewayState::default())
        .manage(mcu::mcp::McuMcpTunnelState::default())
        .manage(gateway::GatewayState::default())
        .manage(Arc::new(auth::state::AuthState::new()))
        .manage(learning::deep_link::LearningDeepLinkState::default())
        .manage(task_bar::TaskbarIndicatorState::new())
        .manage(crate::audit::AuditSinkState::default())
        .manage(crate::content_digest::ContentDigestState::default())
        .manage(crate::task_lifecycle::TaskLifecycleState::default())
}

pub fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    log::info!("LYNX_LIFECYCLE_SETUP_BEGIN");
    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) =
            crate::imager_board_loader::imager_board_loader(handle, "DshanPI-A1".into()).await
        {
            log::warn!("Board loader cache: {e}");
        }
    });
    learning::deep_link::setup(app)?;
    task_bar::setup_taskbar_listeners(app.handle());
    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(Box::<dyn std::error::Error>::from)?;
    app.manage(
        crate::station::Station::open(&data_dir.join("imager-station.sqlite"))
            .map_err(boxed_io_error)?,
    );
    let local_learning = learning::local::LocalLearningState::open(
        &data_dir.join("learning.sqlite"),
        data_dir.clone(),
    )
    .map_err(boxed_io_error)?;
    app.manage(Arc::new(local_learning));
    let panic_marker_path = data_dir.join("diagnostic-panic-marker.json");
    diagnostics::configure_panic_marker(panic_marker_path.clone());
    diagnostics::configure_native_operation_marker(
        data_dir.join("diagnostic-native-operation-marker.json"),
    );
    let diagnostics = diagnostics::DiagnosticState::open(
        &data_dir.join("diagnostics.sqlite"),
        &panic_marker_path,
    )
    .map_err(boxed_io_error)?;
    app.manage(Arc::new(diagnostics));
    let workbench = workbench::WorkbenchState::open(&data_dir.join("workbench.sqlite"))
        .map_err(|error| boxed_io_error(error.to_string()))?;
    let workbench = Arc::new(workbench);
    workbench::flasher::cleanup_rockchip_raw_cache(app.handle());
    let supervisor = supervisor::SupervisorState::open(&data_dir.join("supervisor.sqlite"))
        .map_err(|error| boxed_io_error(error.to_string()))?;
    {
        let workbench_db = workbench
            .db
            .lock()
            .map_err(|error| boxed_io_error(error.to_string()))?;
        let mut supervisor_db = supervisor
            .db
            .lock()
            .map_err(|error| boxed_io_error(error.to_string()))?;
        let synced = supervisor::storage::sync_board_identities(&mut supervisor_db, &workbench_db)
            .map_err(|error| boxed_io_error(error.to_string()))?;
        log::debug!("Synchronized {synced} Linux board identity mapping(s)");
    }
    let reconciled = supervisor::reconcile_interrupted_runs(&supervisor, &workbench)
        .map_err(|error| boxed_io_error(error.to_string()))?;
    if reconciled > 0 {
        log::info!("Reconciled {reconciled} interrupted supervisor run(s)");
    }
    app.manage(Arc::new(supervisor));
    let records = records::RecordCenterState::open(&data_dir.join("records.sqlite"))
        .map_err(|error| boxed_io_error(error.to_string()))?;
    {
        let workbench_db = workbench
            .db
            .lock()
            .map_err(|error| boxed_io_error(error.to_string()))?;
        let mut records_db = records
            .db
            .lock()
            .map_err(|error| boxed_io_error(error.to_string()))?;
        let synced = records::storage::sync_board_identities(&mut records_db, &workbench_db)
            .map_err(|error| boxed_io_error(error.to_string()))?;
        log::debug!("Synchronized {synced} Record Center board identity mapping(s)");
    }
    let records = Arc::new(records);
    app.manage(records.clone());
    app.manage(workbench.clone());
    let restore_app = app.handle().clone();
    let restore_workbench = workbench.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(error) = crate::station::single::restore_history(
            restore_app.state::<crate::station::Station>().inner(), &restore_workbench,
        ) {
            log::warn!("Could not restore single-flash USB bindings: {error}");
        }
    });
    let cloud_sync = cloud_sync::CloudSyncState::open(&data_dir.join("cloud-sync.sqlite"))
        .map_err(boxed_io_error)?;
    app.manage(Arc::new(cloud_sync));
    records::register_audit_sink(app.handle(), records, workbench)
        .map_err(|error| boxed_io_error(error.to_string()))?;
    crate::supervisor::register_task_lifecycle_port(app.handle())
        .map_err(|error| boxed_io_error(error.to_string()))?;
    // This workspace accepts automatic hardware actions only through its port grants and active batch.
    diagnostics::start(app.handle().clone());
    // 启动 USB 设备插拔监听（事件驱动设备扫描，替代前端轮询）
    ch347::device_notifier::start(app.handle().clone());
    if let Err(error) = crate::station::mcp::restore_on_startup(app.handle()) {
        log::warn!("Could not start the configured MCP listener: {error}");
    }
    log::info!("LYNX_LIFECYCLE_SETUP_READY");
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum HardwareClose {
    Idle,
    Pending(u32),
    Confirmed,
}

fn should_block_close(app: &tauri::AppHandle) -> bool {
    let state = app.state::<Mutex<HardwareClose>>();
    if *state.lock().unwrap() == HardwareClose::Confirmed {
        return false;
    }
    let reasons = hardware_safety::active_reasons(app);
    if reasons.is_empty() {
        return false;
    }
    let request_id = {
        let mut current = state.lock().unwrap();
        match *current {
            HardwareClose::Confirmed => return false,
            HardwareClose::Pending(id) => id,
            HardwareClose::Idle => {
                let id = rand::random();
                *current = HardwareClose::Pending(id);
                id
            }
        }
    };
    log::info!("Waiting for hardware shutdown choice: {}", reasons.join("; "));
    if let Err(error) = app.emit_to("main", "hardware-close-blocked", request_id) {
        log::error!("Could not show hardware shutdown confirmation: {error}");
    }
    true
}

#[tauri::command]
pub fn resolve_hardware_close(
    window: tauri::WebviewWindow,
    request_id: u32,
    force: bool,
) -> Result<(), String> {
    let app = window.app_handle();
    let state = app.state::<Mutex<HardwareClose>>();
    {
        let mut current = state.lock().unwrap();
        if window.label() != "main" || *current != HardwareClose::Pending(request_id) {
            return Err("退出请求已失效，请重新关闭窗口。".into());
        }
        *current = if force {
            HardwareClose::Confirmed
        } else {
            HardwareClose::Idle
        };
    }
    if force {
        log::warn!("User confirmed shutdown with active hardware tasks");
        crate::process::stop_hardware_helpers_for_exit();
        app.exit(0);
    }
    Ok(())
}

pub fn handle_window_event(window: &tauri::Window, event: &tauri::WindowEvent) {
    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
        log::info!("LYNX_LIFECYCLE_WINDOW_CLOSE_REQUESTED");
        if window.label() == "main" && should_block_close(window.app_handle()) {
            api.prevent_close();
        } else {
            log::info!("LYNX_LIFECYCLE_WINDOW_CLOSE_ALLOWED");
        }
    }
}

pub fn handle_run_event(app: &tauri::AppHandle, event: tauri::RunEvent) {
    if let tauri::RunEvent::ExitRequested { api, .. } = event {
        log::info!("LYNX_LIFECYCLE_EXIT_REQUESTED");
        if app.get_webview_window("main").is_some() && should_block_close(app) {
            api.prevent_exit();
        } else {
            log::info!("LYNX_LIFECYCLE_EXIT_ALLOWED");
        }
    } else if let tauri::RunEvent::Exit = event {
        log::info!("LYNX_LIFECYCLE_EXIT_CLEANUP");
        // A forced close must also work if a hardware driver is stuck in I/O.
        // Joining the monitoring thread is only appropriate on normal shutdown.
        if *app.state::<Mutex<HardwareClose>>().lock().unwrap() != HardwareClose::Confirmed {
            if let Some(monitor) = app.try_state::<Arc<hardware_monitor::HardwareMonitorState>>() {
                monitor.shutdown(app);
            }
        }
        let workbench = app.state::<Arc<workbench::WorkbenchState>>();
        workbench::ssh_terminal::shutdown_all(workbench.inner());
        log::info!("LYNX_LIFECYCLE_EXIT_COMPLETE");
    }
}

fn boxed_io_error(message: String) -> Box<dyn std::error::Error> {
    Box::new(std::io::Error::other(message))
}
