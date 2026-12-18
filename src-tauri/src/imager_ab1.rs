//! A single, paired AB1 task. Paths come from the native chooser or the local
//! process command line, never from the webview or a deep link.
use crate::hardware_safety::HardwareSafetyState;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

#[derive(Default)]
struct Task {
    pair: Option<PathBuf>,
    package: Option<PathBuf>,
    grant: Option<PathBuf>,
    result: Option<PathBuf>,
    auto: bool,
    started: bool,
    submitted: bool,
    preview: Option<Value>,
    last: Option<Value>,
}
#[derive(Default)]
pub(crate) struct Ab1State {
    task: Mutex<Task>,
    running: AtomicBool,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Action {
    Start,
    Pair,
    Package,
    Grant,
    Status,
    Preview,
    Apply,
}

type RunResult<T> = Result<T, &'static str>;

fn local(p: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(p.components().next(), Some(Component::Prefix(v)) if matches!(v.kind(),Prefix::Disk(_)))
            || p.to_string_lossy().chars().skip(2).any(|c| c == ':')
        {
            return false;
        }
    }
    p.is_absolute() && p.file_name().is_some()
}

fn parse(args: &[String]) -> RunResult<Task> {
    let mut task = Task::default();
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let field = match flag.as_str() {
            "--ab1-pair" => &mut task.pair,
            "--ab1-package" => &mut task.package,
            "--ab1-grant" => &mut task.grant,
            "--ab1-result" => &mut task.result,
            "--ab1-auto" if !task.auto => {
                task.auto = true;
                continue;
            }
            _ => return Err("AB1_ARGUMENTS"),
        };
        let path = PathBuf::from(args.next().ok_or("AB1_ARGUMENTS")?);
        if !local(&path) || field.is_some() {
            return Err("AB1_PATH");
        }
        *field = Some(path);
    }
    if task.pair.is_none()
        || (task.auto && (task.package.is_none() || task.grant.is_none() || task.result.is_none()))
        || (!task.auto && task.grant.is_some())
    {
        return Err("AB1_ARGUMENTS");
    }
    if let Some(ref p) = task.result {
        if !p
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("json"))
            || !matches!(p.try_exists(), Ok(false))
        {
            return Err("AB1_RESULT_EXISTS");
        }
    }
    Ok(task)
}

fn runtime(app: &AppHandle) -> RunResult<PathBuf> {
    let dir = app
        .path()
        .resource_dir()
        .map_err(|_| "AB1_RUNTIME")?
        .join("ab1");
    let manifest = include_str!(concat!(env!("OUT_DIR"), "/ab1.sha256"));
    if manifest.is_empty() {
        return Err("AB1_RUNTIME");
    }
    for line in manifest.lines() {
        let (expected, name) = line.split_once(' ').ok_or("AB1_RUNTIME")?;
        let bytes = fs::read(dir.join(name)).map_err(|_| "AB1_RUNTIME")?;
        if format!("{:x}", Sha256::digest(&bytes)) != expected {
            return Err("AB1_RUNTIME_HASH");
        }
    }
    Ok(dir)
}

fn worker(app: &AppHandle, task: &Task, action: &str) -> RunResult<Value> {
    let dir = runtime(app)?;
    let _activity = app
        .state::<HardwareSafetyState>()
        .try_begin("Imager", "A/B 系统升级", "A1 AB1")
        .map_err(|_| "AB1_BUSY")?;
    // A dedicated task window must not race a manual action in another instance.
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(std::env::temp_dir().join("lynx-imager-ab1.lock"))
        .map_err(|_| "AB1_BUSY")?;
    fs2::FileExt::try_lock_exclusive(&lock).map_err(|_| "AB1_BUSY")?;
    if task.pair.is_none()
        || (action != "status" && task.package.is_none())
        || (action == "apply" && (task.grant.is_none() || (!task.auto && task.preview.is_none())))
    {
        return Err("AB1_MISSING_INPUT");
    }
    let request = json!({"action":action,"pair":task.pair,"package":task.package,"grant":task.grant,
                       "auto":task.auto,"preview":task.preview});
    let mut cmd = Command::new(dir.join("python.exe"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .current_dir(&dir)
        .args(["-I", "-B", "-S", "-m", "ab1_gui"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "AB1_RUNTIME")?;
    let mut result = None;
    let mut submitting = false;
    if child
        .stdin
        .take()
        .unwrap()
        .write_all(request.to_string().as_bytes())
        .is_ok()
    {
        for line in BufReader::new(child.stdout.take().unwrap())
            .lines()
            .map_while(Result::ok)
        {
            let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if msg["stage"].is_string() {
                submitting |= msg["stage"] == "submitting";
                let _ = app.emit_to("main", "imager-ab1-progress", &msg);
            } else if matches!(
                msg["state"].as_str(),
                Some("failed" | "unknown" | "submitted" | "preview" | "status")
            ) {
                result = Some(msg);
            }
        }
    }
    // Only publish the final result after Python has exited and COM is closed.
    if child.wait().is_ok_and(|status| status.success()) {
        if let Some(msg) = result {
            return Ok(msg);
        }
    }
    if submitting || action == "apply" {
        Ok(json!({"state":"unknown","error":"AB1_APPLY_UNKNOWN"}))
    } else {
        Err("AB1_WORKER")
    }
}

fn run_action(app: &AppHandle, task: &mut Task, action: &str) -> Value {
    let report = worker(app, task, action).unwrap_or_else(|e| json!({"state":"failed","error":e}));
    task.preview = if report["state"] == "preview" {
        Some(report["expected"].clone())
    } else {
        None
    };
    if action == "apply" {
        task.submitted = true;
    }
    report
}

fn response(task: &Task) -> Value {
    json!({"paired":task.pair.is_some(),"hasGrant":task.grant.is_some(),
        "package":task.package.as_ref().and_then(|p|p.file_name()).and_then(|v|v.to_str()),
        "report":task.last,"submitted":task.submitted,"automatic":task.auto})
}

fn start_task(app: &AppHandle, task: &mut Task) -> Value {
    let out = task.result.clone();
    let mut temp = None;
    if let Some(ref path) = out {
        temp = path
            .parent()
            .and_then(|p| tempfile::NamedTempFile::new_in(p).ok());
        if temp.is_none() || !matches!(path.try_exists(), Ok(false)) {
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_secs(2)).await;
                handle.exit(4);
            });
            return json!({"state":"failed","error":"AB1_RESULT_PATH"});
        }
    }
    let action = if task.auto {
        "apply"
    } else if task.package.is_some() {
        "preview"
    } else {
        "status"
    };
    let mut report = run_action(app, task, action);
    if let (Some(mut f), Some(path)) = (temp, out) {
        if writeln!(f, "{report}").is_err()
            || f.as_file().sync_all().is_err()
            || f.persist_noclobber(path).is_err()
        {
            report["result_error"] = json!("AB1_RESULT_PATH");
        }
        let code = if report["result_error"].is_string() {
            4
        } else {
            match report["state"].as_str() {
                Some("failed") => 2,
                Some("unknown") => 3,
                _ => 0,
            }
        };
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            handle.exit(code);
        });
    }
    report
}

fn dispatch(app: AppHandle, action: Action) -> Result<Value, String> {
    let state = app.state::<Ab1State>();
    let mut t = state.task.try_lock().map_err(|_| "AB1_BUSY")?;
    if let Action::Start = action {
        let first = !std::mem::replace(&mut t.started, true);
        if first && t.pair.is_some() {
            state.running.store(true, Ordering::Release);
            t.last = Some(start_task(&app, &mut t));
            state.running.store(false, Ordering::Release);
        }
        return Ok(response(&t));
    }
    if t.result.is_some() || (t.submitted && !matches!(action, Action::Status)) {
        return Err("AB1_STATUS_ONLY".into());
    }
    match action {
        Action::Pair | Action::Grant | Action::Package => {
            let dialog = app.dialog().file();
            let dialog = match action {
                Action::Pair => dialog.set_title("选择 A1 配对记录"),
                Action::Grant => dialog.set_title("选择本次升级授权"),
                _ => dialog
                    .set_title("选择 A/B 升级包")
                    .add_filter("A1 AB1", &["a1up"]),
            };
            if let Some(file) = dialog.blocking_pick_file() {
                let p = file.into_path().map_err(|_| "AB1_PATH")?;
                if !local(&p) {
                    return Err("AB1_PATH".into());
                }
                if matches!(action, Action::Grant) {
                    t.grant = Some(p);
                } else {
                    if matches!(action, Action::Pair) {
                        t.pair = Some(p);
                    } else {
                        t.package = Some(p);
                    }
                    t.grant = None;
                    t.preview = None;
                    t.last = None;
                }
            }
        }
        _ => {
            let op = match action {
                Action::Status => "status",
                Action::Preview => "preview",
                Action::Apply => "apply",
                _ => unreachable!(),
            };
            t.last = Some(run_action(&app, &mut t, op));
        }
    }
    Ok(response(&t))
}

#[tauri::command]
pub(crate) async fn imager_ab1(app: AppHandle, action: Action) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || dispatch(app, action))
        .await
        .map_err(|_| "AB1_WORKER")?
}

/// Keep the production page, but start no background USB, MCP, or first-use tasks.
/// Only this restricted IPC registry is reachable from the dedicated window.
pub(crate) fn launch(mut ctx: tauri::Context<tauri::Wry>, args: &[String]) {
    let task = match parse(args) {
        Ok(t) => t,
        Err(_) => std::process::exit(2),
    };
    ctx.config_mut().identifier.push_str(".ab1");
    tauri::Builder::default()
        .manage(Ab1State {
            task: Mutex::new(task),
            ..Default::default()
        })
        .manage(HardwareSafetyState::default())
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("ab1")
                .js_init_script("window.__LYNX_AB1_TASK__=true;")
                .build(),
        )
        .invoke_handler(tauri::generate_handler![imager_ab1])
        .on_window_event(|w, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if w.state::<Ab1State>().running.load(Ordering::Acquire) {
                    api.prevent_close();
                }
            }
        })
        .run(ctx)
        .expect("AB1 task window");
}
