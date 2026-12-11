#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod constants;
mod dungeon_plans;
mod exporter;
mod live_sync;
mod models;
mod optimizer;

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, RwLock};
use std::time::SystemTime;

use axum::extract::{Multipart, Path as AxumPath, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

use crate::constants::RUNE_SETS;
use crate::dungeon_plans::{
    load_plans, new_plan_id, normalize_plan, save_plans, validate_plan, DungeonPlan, DUNGEONS,
};
use crate::exporter::{
    cleanup_stale_hosts_if_needed, install_ca_windows, is_admin, remove_hosts, run_diagnostics,
    BattleCaptureMode, ExporterController,
};
use crate::models::{
    compute_build_stats, load_account_file, parse_account_value, AccountData, AccountSummary,
};
use crate::optimizer::{optimize_multi, optimize_single, MultiOptimizeItem, OptimizeRequest};

static INDEX_HTML: &str = include_str!("../assets/index.html");
const API_TOKEN_PLACEHOLDER: &str = "__SW_API_TOKEN__";

fn generate_api_token() -> String {
    let mut bytes = [0_u8; 32];
    #[cfg(windows)]
    {
        use std::ffi::c_void;

        #[link(name = "bcrypt")]
        extern "system" {
            fn BCryptGenRandom(
                algorithm: *mut c_void,
                buffer: *mut u8,
                buffer_len: u32,
                flags: u32,
            ) -> i32;
        }

        const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                bytes.as_mut_ptr(),
                bytes.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        assert_eq!(
            status, 0,
            "BCryptGenRandom failed with NTSTATUS {status:#010x}"
        );
    }
    #[cfg(not(windows))]
    {
        use std::io::Read;
        std::fs::File::open("/dev/urandom")
            .and_then(|mut file| file.read_exact(&mut bytes))
            .expect("failed to read OS randomness");
    }
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        write!(&mut token, "{byte:02x}").unwrap();
    }
    token
}

type FileValidationCache = Mutex<HashMap<PathBuf, (u64, Option<SystemTime>, bool)>>;

struct AppState {
    root_dir: PathBuf,
    data_dir: PathBuf,
    certs_dir: PathBuf,
    icons_dir: PathBuf,
    config_path: PathBuf,
    default_root: PathBuf,
    data_mode: String,
    api_token: String,
    account: RwLock<Option<AccountData>>,
    dungeon_plans: RwLock<Vec<DungeonPlan>>,
    locked_units: RwLock<HashSet<i64>>,
    locked_runes: RwLock<HashSet<i64>>,
    exporter: Arc<ExporterController>,
    http_client: reqwest::Client,
    file_validation_cache: FileValidationCache,
}

const APP_DIR_NAME: &str = "SW-Toolkit";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AppConfig {
    #[serde(default)]
    data_dir: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct ResolvedWorkDirs {
    root: PathBuf,
    data: PathBuf,
    certs: PathBuf,
    icons: PathBuf,
    config_path: PathBuf,
    default_root: PathBuf,
    mode: String,
}

#[derive(Debug, Clone, Serialize)]
struct DataFileInfo {
    name: String,
    size: u64,
    modified: Option<String>,
    is_latest: bool,
}

fn validate_data_filename(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." {
        return Err("文件名不能为空".to_string());
    }
    if name.contains('\\') || name.contains('/') || name.contains(':') {
        return Err("文件名不能包含路径".to_string());
    }
    if !name.to_ascii_lowercase().ends_with(".json") {
        return Err("只允许 JSON 文件".to_string());
    }
    Ok(name.to_string())
}

fn list_data_files(data_dir: &std::path::Path, cache: &FileValidationCache) -> Vec<DataFileInfo> {
    let mut files: Vec<DataFileInfo> = std::fs::read_dir(data_dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.to_ascii_lowercase().ends_with(".json") {
                return None;
            }
            let meta = e.metadata().ok()?;
            let modified_time = meta.modified().ok();
            let path = e.path();
            let cached = cache
                .lock()
                .ok()
                .and_then(|g| g.get(&path).copied())
                .filter(|(size, modified, _)| *size == meta.len() && *modified == modified_time)
                .map(|(_, _, valid)| valid);
            let valid = match cached {
                Some(valid) => valid,
                None => {
                    let valid = load_account_file(&path).is_ok();
                    if let Ok(mut guard) = cache.lock() {
                        guard.insert(path, (meta.len(), modified_time, valid));
                    }
                    valid
                }
            };
            if !valid {
                return None;
            }
            let modified = modified_time.map(|t| {
                DateTime::<Local>::from(t)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            });
            Some(DataFileInfo {
                is_latest: name.eq_ignore_ascii_case("latest.json"),
                name,
                size: meta.len(),
                modified,
            })
        })
        .collect();
    files.sort_by(|a, b| {
        b.is_latest
            .cmp(&a.is_latest)
            .then_with(|| b.modified.cmp(&a.modified))
            .then_with(|| a.name.cmp(&b.name))
    });
    files
}

fn account_uses_file(account: &AccountData, filename: &str) -> bool {
    std::path::Path::new(&account.source_file)
        .file_name()
        .map(|n| n.to_string_lossy().eq_ignore_ascii_case(filename))
        .unwrap_or(false)
}

fn executable_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn installed_default_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| executable_dir())
        .join(APP_DIR_NAME)
}

fn is_portable_mode(exe_dir: &Path) -> bool {
    exe_dir.join("data").exists() || exe_dir.join("portable.flag").exists()
}

fn config_path_for_mode(exe_dir: &Path, portable: bool) -> PathBuf {
    if portable {
        exe_dir.join("sw-toolkit.config.json")
    } else {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| exe_dir.to_path_buf())
            .join(APP_DIR_NAME)
            .join("config.json")
    }
}

fn read_config(path: &Path) -> AppConfig {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_config(path: &Path, config: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
    }
    let text = serde_json::to_string_pretty(config).map_err(|e| format!("序列化配置失败: {e}"))?;
    crate::exporter::write_file_atomic(path, text.as_bytes())
        .map_err(|e| format!("保存配置失败: {e}"))
}

fn ensure_work_subdirs(root: &Path) -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let data = root.join("data");
    let certs = root.join("certs");
    let icons = root.join("cache").join("icons");
    std::fs::create_dir_all(&data).map_err(|e| format!("创建数据目录失败: {e}"))?;
    std::fs::create_dir_all(&certs).map_err(|e| format!("创建证书目录失败: {e}"))?;
    std::fs::create_dir_all(&icons).map_err(|e| format!("创建缓存目录失败: {e}"))?;
    Ok((data, certs, icons))
}

fn resolve_work_dirs() -> ResolvedWorkDirs {
    let exe_dir = executable_dir();
    let portable = is_portable_mode(&exe_dir);
    let config_path = config_path_for_mode(&exe_dir, portable);
    let config = read_config(&config_path);
    let default_root = if portable {
        exe_dir.clone()
    } else {
        installed_default_root()
    };
    let (root, mode) = match config.data_dir.filter(|p| !p.as_os_str().is_empty()) {
        Some(custom) => (custom, "custom".to_string()),
        None => (
            default_root.clone(),
            if portable { "portable" } else { "installed" }.to_string(),
        ),
    };
    let (data, certs, icons) = ensure_work_subdirs(&root)
        .unwrap_or_else(|e| panic!("无法初始化数据目录 {}: {e}", root.display()));
    ResolvedWorkDirs {
        root,
        data,
        certs,
        icons,
        config_path,
        default_root,
        mode,
    }
}

fn normalized_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(name) => {
                normalized.push(name);
                if let Ok(canonical) = std::fs::canonicalize(&normalized) {
                    normalized = canonical;
                }
            }
        }
    }
    normalized
}

fn os_str_eq(a: &std::ffi::OsStr, b: &std::ffi::OsStr) -> bool {
    #[cfg(windows)]
    {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn path_components_equal(a: Component<'_>, b: Component<'_>) -> bool {
    match (a, b) {
        (Component::Prefix(a), Component::Prefix(b)) => os_str_eq(a.as_os_str(), b.as_os_str()),
        (Component::RootDir, Component::RootDir)
        | (Component::CurDir, Component::CurDir)
        | (Component::ParentDir, Component::ParentDir) => true,
        (Component::Normal(a), Component::Normal(b)) => os_str_eq(a, b),
        _ => false,
    }
}

fn path_starts_with(path: &Path, base: &Path) -> bool {
    let mut path_components = path.components();
    for base_component in base.components() {
        if !path_components
            .next()
            .map(|component| path_components_equal(component, base_component))
            .unwrap_or(false)
        {
            return false;
        }
    }
    true
}

fn paths_overlap(a: &Path, b: &Path) -> bool {
    let a = normalized_path(a);
    let b = normalized_path(b);
    path_starts_with(&a, &b) || path_starts_with(&b, &a)
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    let a = normalized_path(a);
    let b = normalized_path(b);
    path_starts_with(&a, &b) && path_starts_with(&b, &a)
}

fn copy_dir_contents(src: &Path, dst: &Path) -> Result<(), String> {
    if !src.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(dst).map_err(|e| format!("创建目标目录失败: {e}"))?;
    let entries = std::fs::read_dir(src).map_err(|e| format!("读取目录失败: {e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("读取目录项失败: {e}"))?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|e| format!("读取文件类型失败: {e}"))?;
        if file_type.is_dir() {
            copy_dir_contents(&src_path, &dst_path)?;
        } else if file_type.is_file() {
            std::fs::copy(&src_path, &dst_path)
                .map_err(|e| format!("复制文件失败 {}: {e}", src_path.display()))?;
        }
    }
    Ok(())
}

fn migrate_work_data(source_root: &Path, target_root: &Path, mode: &str) -> Result<(), String> {
    if mode != "copy" && mode != "move" {
        return Err("迁移模式只能是 copy 或 move".to_string());
    }
    let source_root = normalized_path(source_root);
    let target_root = normalized_path(target_root);
    if paths_equal(&source_root, &target_root) {
        return Ok(());
    }
    if paths_overlap(&source_root, &target_root) {
        return Err("新数据目录不能与当前数据目录互相包含".to_string());
    }
    std::fs::create_dir_all(&target_root).map_err(|e| format!("创建目标目录失败: {e}"))?;
    for subdir in ["data", "certs", "cache"] {
        let src = source_root.join(subdir);
        let dst = target_root.join(subdir);
        copy_dir_contents(&src, &dst)?;
        if mode == "move" && src.exists() {
            std::fs::remove_dir_all(&src)
                .map_err(|e| format!("移动目录失败 {}: {e}", src.display()))?;
        }
    }
    Ok(())
}

fn render_index(api_token: &str) -> Html<String> {
    Html(INDEX_HTML.replace(API_TOKEN_PLACEHOLDER, api_token))
}

async fn serve_index(State(state): State<Arc<AppState>>) -> Html<String> {
    render_index(&state.api_token)
}

async fn serve_icon(
    State(state): State<Arc<AppState>>,
    AxumPath(filename): AxumPath<String>,
) -> Response {
    // Sanitize filename (allow only safe characters)
    if filename.is_empty()
        || !filename
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
        || filename.contains("..")
    {
        return (StatusCode::BAD_REQUEST, "invalid icon name").into_response();
    }

    let local_path = state.icons_dir.join(&filename);
    if let Ok(bytes) = tokio::fs::read(&local_path).await {
        return (
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "public, max-age=86400"),
            ],
            bytes,
        )
            .into_response();
    }

    let url = format!("https://swarfarm.com/static/herders/images/monsters/{filename}");
    if let Ok(resp) = state.http_client.get(&url).send().await {
        if resp.status().is_success() {
            if let Ok(bytes) = resp.bytes().await {
                let _ = tokio::fs::write(&local_path, &bytes).await;
                return (
                    [
                        (header::CONTENT_TYPE, "image/png"),
                        (header::CACHE_CONTROL, "public, max-age=86400"),
                    ],
                    bytes.to_vec(),
                )
                    .into_response();
            }
        }
    }
    StatusCode::NOT_FOUND.into_response()
}

async fn api_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let running = state.exporter.running.load(Ordering::SeqCst);
    let diag = tokio::task::spawn_blocking(move || run_diagnostics(running))
        .await
        .unwrap_or_else(|_| run_diagnostics(running));

    let files = list_data_files(&state.data_dir, &state.file_validation_cache);

    let has_account = state.account.read().map(|g| g.is_some()).unwrap_or(false);
    Json(json!({
        "is_admin": is_admin(),
        "exporter_running": running,
        "last_export_at": state.exporter.get_last_export_at(),
        "live_updates": state.exporter.get_live_updates(),
        "battle_capture": state.exporter.battle_capture_status(),
        "diagnostics": diag,
        "logs": state.exporter.get_logs(),
        "data_files": files,
        "has_account": has_account,
        "rune_sets": RUNE_SETS,
        "data_root": state.root_dir,
        "data_mode": state.data_mode,
        "default_data_root": state.default_root,
        "config_path": state.config_path,
    }))
}

#[derive(Deserialize)]
struct SetDataDirPayload {
    path: String,
    #[serde(default)]
    mode: Option<String>,
}

async fn api_set_data_dir(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<SetDataDirPayload>,
) -> impl IntoResponse {
    if state.exporter.running.load(Ordering::SeqCst) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "请先停止 Steam 抓包，再切换数据目录"})),
        );
    }
    let path = payload.path.trim();
    if path.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "数据目录不能为空"})),
        );
    }
    let target = PathBuf::from(path);
    if !target.is_absolute() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "请使用完整绝对路径，例如 D:\\SW-Toolkit"})),
        );
    }
    if paths_equal(&target, &state.root_dir) {
        return (
            StatusCode::OK,
            Json(json!({"ok": true, "restart_required": false, "data_root": target})),
        );
    }
    if paths_overlap(&target, &state.root_dir) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "新数据目录不能与当前数据目录互相包含"})),
        );
    }
    let mode = payload.mode.unwrap_or_else(|| "copy".to_string());
    let source = state.root_dir.clone();
    let target_for_migration = target.clone();
    let migration = tokio::task::spawn_blocking(move || {
        migrate_work_data(&source, &target_for_migration, &mode)
    })
    .await;
    match migration {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return (StatusCode::BAD_REQUEST, Json(json!({"detail": e}))),
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"detail": format!("迁移数据失败: {e}")})),
            )
        }
    }
    let config = if paths_equal(&target, &state.default_root) {
        AppConfig::default()
    } else {
        AppConfig {
            data_dir: Some(target.clone()),
        }
    };
    if let Err(e) = write_config(&state.config_path, &config) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail": e})),
        );
    }
    (
        StatusCode::OK,
        Json(json!({"ok": true, "restart_required": true, "data_root": target})),
    )
}

fn elevation_command(exe: &Path) -> Command {
    let mut command = Command::new("powershell");
    command
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "Start-Process -FilePath $env:SW_TOOLKIT_EXE -Verb RunAs",
        ])
        .env("SW_TOOLKIT_EXE", exe);
    command
}

async fn api_elevate() -> impl IntoResponse {
    if is_admin() {
        return (
            StatusCode::OK,
            Json(json!({"ok": true, "message": "当前已经是管理员权限"})),
        );
    }
    if let Ok(exe) = std::env::current_exe() {
        let res = elevation_command(&exe).spawn();
        if res.is_ok() {
            tokio::spawn(async {
                tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                std::process::exit(0);
            });
            return (
                StatusCode::OK,
                Json(json!({"ok": true, "message": "正在以管理员身份重启软件..."})),
            );
        }
    }
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"ok": false, "message": "无法请求管理员提权"})),
    )
}

async fn api_install_cert(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let dir = state.certs_dir.clone();
    match tokio::task::spawn_blocking(move || install_ca_windows(&dir)).await {
        Ok(Ok(msg)) => {
            state.exporter.push_log(&msg);
            (StatusCode::OK, Json(json!({"ok": true, "message": msg})))
        }
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "detail": e})),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"ok": false, "detail": e.to_string()})),
        ),
    }
}

async fn api_clean_hosts(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match tokio::task::spawn_blocking(remove_hosts).await {
        Ok(Ok(())) => {
            state
                .exporter
                .push_log("已清理 hosts 中所有 qpyou.cn 残留并刷新 DNS。");
            (
                StatusCode::OK,
                Json(json!({"ok": true, "message": "已清理 hosts 残留并刷新 DNS"})),
            )
        }
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "detail": e})),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"ok": false, "detail": e.to_string()})),
        ),
    }
}

async fn api_exporter_start(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let st = Arc::clone(&state);
    let on_export: Arc<dyn Fn(PathBuf, Value) + Send + Sync> = Arc::new(move |path, val| {
        if let Ok(acc) = parse_account_value(&val, &path.to_string_lossy()) {
            if let Ok(mut g) = st.account.write() {
                *g = Some(acc);
            }
        }
    });

    match state
        .exporter
        .start(state.certs_dir.clone(), state.data_dir.clone(), on_export)
        .await
    {
        Ok(()) => (
            StatusCode::OK,
            Json(json!({"ok": true, "message": "Steam 抓包代理已启动"})),
        ),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "detail": e})),
        ),
    }
}

async fn api_exporter_stop(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    state.exporter.stop();
    (
        StatusCode::OK,
        Json(json!({"ok": true, "message": "已停止抓包并还原 hosts"})),
    )
}

#[derive(Deserialize)]
struct BattleCaptureStartRequest {
    mode: String,
}

async fn api_battle_capture_start(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<BattleCaptureStartRequest>,
) -> impl IntoResponse {
    if !state.exporter.running.load(Ordering::SeqCst) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "detail": "请先启动 Steam 抓包，再开启战斗报文保存"})),
        );
    }
    let mode = match payload.mode.as_str() {
        "next" => BattleCaptureMode::Next,
        "continuous" => BattleCaptureMode::Continuous,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"ok": false, "detail": "未知的战斗报文保存模式"})),
            )
        }
    };
    match state.exporter.start_battle_capture(&state.data_dir, mode) {
        Ok(file) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "message": format!("已开始保存战斗报文: {}", file.display()),
                "battle_capture": state.exporter.battle_capture_status(),
            })),
        ),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "detail": e})),
        ),
    }
}

async fn api_battle_capture_stop(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let file = state.exporter.stop_battle_capture();
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "message": file.map(|p| format!("已停止保存战斗报文: {}", p.display()))
                .unwrap_or_else(|| "当前没有正在保存的战斗报文".to_string()),
            "battle_capture": state.exporter.battle_capture_status(),
        })),
    )
}

async fn api_get_account(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let guard = state.account.read().unwrap();
    let Some(acc) = guard.as_ref() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "尚未加载账号数据，请先一键导出或导入 JSON 文件。"})),
        );
    };

    let locked_u = state.locked_units.read().unwrap();
    let locked_r = state.locked_runes.read().unwrap();

    let mut mons: Vec<_> = acc
        .monsters
        .values()
        .map(|m| {
            let eq: Vec<_> = m
                .equipped_rune_ids
                .iter()
                .filter_map(|id| acc.runes.get(id))
                .collect();
            let cur = compute_build_stats(m, &eq, false, &Default::default());
            m.to_dto(Some(cur), locked_u.contains(&m.unit_id))
        })
        .collect();
    mons.sort_by(|a, b| {
        b.stars
            .cmp(&a.stars)
            .then(b.level.cmp(&a.level))
            .then(b.awaken_level.cmp(&a.awaken_level))
            .then(b.equipped_count.cmp(&a.equipped_count))
            .then(a.name.cmp(&b.name))
    });

    let mut runes_all: Vec<_> = acc.runes.values().collect();
    runes_all.sort_by(|a, b| {
        a.slot.cmp(&b.slot).then_with(|| {
            b.efficiency
                .partial_cmp(&a.efficiency)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    let runes_dto: Vec<_> = runes_all
        .iter()
        .map(|r| {
            let owner = acc
                .monsters
                .get(&r.occupied_id)
                .map(|m| m.name.as_str())
                .unwrap_or("仓库");
            r.to_dto(owner)
        })
        .collect();
    let mut top_runes = runes_dto.clone();
    top_runes.sort_by(|a, b| {
        b.efficiency
            .partial_cmp(&a.efficiency)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    top_runes.truncate(200);

    let mut artifacts: Vec<_> = acc.artifacts.values().cloned().collect();
    artifacts.sort_by_key(|g| g.id);
    let mut relics: Vec<_> = acc.relics.values().cloned().collect();
    relics.sort_by_key(|g| g.id);

    (
        StatusCode::OK,
        Json(json!({
            "summary": acc.summary(),
            "monsters": mons,
            "shrine": acc.shrine,
            "top_runes": top_runes,
            "runes": runes_dto,
            "artifacts": artifacts,
            "relics": relics,
            "locked_unit_ids": locked_u.iter().copied().collect::<Vec<_>>(),
            "locked_rune_ids": locked_r.iter().copied().collect::<Vec<_>>(),
        })),
    )
}

#[derive(Deserialize)]
struct LoadFilePayload {
    filename: String,
}

async fn api_load_file(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<LoadFilePayload>,
) -> impl IntoResponse {
    let fname = match validate_data_filename(&payload.filename) {
        Ok(name) => name,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({"detail": e}))),
    };
    let target = state.data_dir.join(&fname);
    match load_account_file(&target) {
        Ok(acc) => {
            let summary = acc.summary();
            *state.account.write().unwrap() = Some(acc);
            state.locked_units.write().unwrap().clear();
            state.locked_runes.write().unwrap().clear();
            (
                StatusCode::OK,
                Json(json!({"ok": true, "summary": summary})),
            )
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"detail": e}))),
    }
}

async fn api_upload(
    State(state): State<Arc<AppState>>,
    mut multipart: Multipart,
) -> impl IntoResponse {
    while let Ok(Some(field)) = multipart.next_field().await {
        let filename = field.file_name().unwrap_or("uploaded.json").to_string();
        let filename = match validate_data_filename(&filename) {
            Ok(name) => name,
            Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({"detail": e}))),
        };
        if let Ok(bytes) = field.bytes().await {
            if let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
                let save_path = state.data_dir.join(&filename);
                let acc = match parse_account_value(&val, &save_path.to_string_lossy()) {
                    Ok(acc) => acc,
                    Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({"detail": e}))),
                };
                if let Err(e) = std::fs::write(&save_path, &bytes) {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({"detail": format!("保存文件失败: {e}")})),
                    );
                }
                if let Ok(mut guard) = state.file_validation_cache.lock() {
                    guard.remove(&save_path);
                }
                let summary = acc.summary();
                *state.account.write().unwrap() = Some(acc);
                return (
                    StatusCode::OK,
                    Json(json!({"ok": true, "summary": summary})),
                );
            }
        }
    }
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"detail": "上传文件解析失败"})),
    )
}

fn reload_latest_account(state: &AppState) -> Result<AccountSummary, String> {
    let latest = state.data_dir.join("latest.json");
    let account = load_account_file(&latest)?;
    let summary = account.summary();
    *state.account.write().unwrap() = Some(account);
    if let Ok(mut cache) = state.file_validation_cache.lock() {
        cache.remove(&latest);
    }
    Ok(summary)
}

async fn api_sync_latest(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let st = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let running = st.exporter.running.load(Ordering::SeqCst);
        if running {
            st.exporter.flush_snapshot(&st.data_dir)?;
        }
        let summary = reload_latest_account(&st)?;
        Ok::<_, String>((summary, running, st.exporter.get_live_updates()))
    })
    .await;

    match result {
        Ok(Ok((summary, running, live_updates))) => {
            let message = if running {
                format!("已同步游戏内最新变更并重新加载账号（累计 {live_updates} 次实时同步）")
            } else {
                "已重新加载本地最新导出（当前抓包未运行）".to_string()
            };
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "message": message, "summary": summary })),
            )
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "detail": e }))),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "detail": format!("同步任务失败: {e}") })),
        ),
    }
}

#[derive(Deserialize)]
struct RenameFilePayload {
    old_name: String,
    new_name: String,
}

async fn api_rename_data_file(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<RenameFilePayload>,
) -> impl IntoResponse {
    let old_name = match validate_data_filename(&payload.old_name) {
        Ok(name) => name,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({"detail": e}))),
    };
    let new_name = match validate_data_filename(&payload.new_name) {
        Ok(name) => name,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({"detail": e}))),
    };
    if old_name.eq_ignore_ascii_case("latest.json") || new_name.eq_ignore_ascii_case("latest.json")
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "latest.json 是自动导出文件，不能重命名"})),
        );
    }
    let src = state.data_dir.join(&old_name);
    let dst = state.data_dir.join(&new_name);
    if !src.is_file() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"detail": "原文件不存在"})),
        );
    }
    if dst.exists() {
        return (
            StatusCode::CONFLICT,
            Json(json!({"detail": "目标文件名已存在"})),
        );
    }
    if let Err(e) = std::fs::rename(&src, &dst) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail": format!("重命名失败: {e}")})),
        );
    }
    if let Ok(mut guard) = state.account.write() {
        if let Some(acc) = guard.as_mut() {
            if account_uses_file(acc, &old_name) {
                acc.source_file = dst.to_string_lossy().to_string();
            }
        }
    }
    (StatusCode::OK, Json(json!({"ok": true, "name": new_name})))
}

#[derive(Deserialize)]
struct DeleteFilePayload {
    filename: String,
}

async fn api_delete_data_file(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<DeleteFilePayload>,
) -> impl IntoResponse {
    let filename = match validate_data_filename(&payload.filename) {
        Ok(name) => name,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({"detail": e}))),
    };
    if filename.eq_ignore_ascii_case("latest.json") {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "latest.json 是自动导出文件，不能删除"})),
        );
    }
    let target = state.data_dir.join(&filename);
    if !target.is_file() {
        return (StatusCode::NOT_FOUND, Json(json!({"detail": "文件不存在"})));
    }
    if let Err(e) = std::fs::remove_file(&target) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail": format!("删除失败: {e}")})),
        );
    }
    let clear_account = state
        .account
        .read()
        .ok()
        .and_then(|g| g.as_ref().map(|acc| account_uses_file(acc, &filename)))
        .unwrap_or(false);
    if clear_account {
        *state.account.write().unwrap() = None;
        state.locked_units.write().unwrap().clear();
        state.locked_runes.write().unwrap().clear();
    }
    (StatusCode::OK, Json(json!({"ok": true})))
}

async fn api_get_dungeon_plans(State(state): State<Arc<AppState>>) -> Json<Value> {
    let plans = state.dungeon_plans.read().unwrap().clone();
    Json(json!({ "plans": plans, "dungeons": DUNGEONS }))
}

async fn api_save_dungeon_plan(
    State(state): State<Arc<AppState>>,
    Json(mut plan): Json<DungeonPlan>,
) -> impl IntoResponse {
    let account = state.account.read().unwrap().clone();
    let Some(account) = account else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "detail": "尚未加载账号数据" })),
        );
    };
    normalize_plan(&mut plan);
    if let Err(e) = validate_plan(&plan, &account) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "detail": e })));
    }
    if plan.id.is_empty() {
        plan.id = new_plan_id();
    }

    let mut guard = state.dungeon_plans.write().unwrap();
    let mut next = guard.clone();
    if let Some(existing) = next.iter_mut().find(|p| p.id == plan.id) {
        *existing = plan.clone();
    } else {
        next.push(plan.clone());
    }
    if let Err(e) = save_plans(&state.data_dir.join("dungeon_plans.json"), &next) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "detail": e })),
        );
    }
    *guard = next;
    (StatusCode::OK, Json(json!({ "ok": true, "plan": plan })))
}

async fn api_delete_dungeon_plan(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    let mut guard = state.dungeon_plans.write().unwrap();
    if !guard.iter().any(|p| p.id == id) {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "detail": "配装方案不存在" })),
        );
    }
    let next: Vec<_> = guard.iter().filter(|p| p.id != id).cloned().collect();
    if let Err(e) = save_plans(&state.data_dir.join("dungeon_plans.json"), &next) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "detail": e })),
        );
    }
    *guard = next;
    (StatusCode::OK, Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct LockPayload {
    unit_id: Option<i64>,
    #[serde(default)]
    rune_ids: Vec<i64>,
    locked: bool,
}

async fn api_lock(State(state): State<Arc<AppState>>, Json(p): Json<LockPayload>) -> Json<Value> {
    if let Some(uid) = p.unit_id {
        let mut g = state.locked_units.write().unwrap();
        if p.locked {
            g.insert(uid);
        } else {
            g.remove(&uid);
        }
    }
    if !p.rune_ids.is_empty() {
        let mut g = state.locked_runes.write().unwrap();
        for rid in p.rune_ids {
            if p.locked {
                g.insert(rid);
            } else {
                g.remove(&rid);
            }
        }
    }
    Json(json!({"ok": true}))
}

async fn api_optimize_single(
    State(state): State<Arc<AppState>>,
    Json(req): Json<OptimizeRequest>,
) -> impl IntoResponse {
    let acc_opt = state.account.read().unwrap().clone();
    let Some(acc) = acc_opt else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "尚未加载账号数据"})),
        );
    };
    let lu = state.locked_units.read().unwrap().clone();
    let lr = state.locked_runes.read().unwrap().clone();

    match tokio::task::spawn_blocking(move || optimize_single(&acc, &req, &lu, &lr)).await {
        Ok(Ok(res)) => (StatusCode::OK, Json(serde_json::to_value(res).unwrap())),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({"detail": e}))),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail": e.to_string()})),
        ),
    }
}

#[derive(Deserialize)]
struct MultiOptPayload {
    items: Vec<MultiOptimizeItem>,
}

async fn api_optimize_multi(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<MultiOptPayload>,
) -> impl IntoResponse {
    let acc_opt = state.account.read().unwrap().clone();
    let Some(acc) = acc_opt else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "尚未加载账号数据"})),
        );
    };
    let lu = state.locked_units.read().unwrap().clone();
    let lr = state.locked_runes.read().unwrap().clone();

    match tokio::task::spawn_blocking(move || optimize_multi(&acc, &payload.items, &lu, &lr)).await
    {
        Ok(Ok(res)) => (StatusCode::OK, Json(serde_json::to_value(res).unwrap())),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({"detail": e}))),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail": e.to_string()})),
        ),
    }
}

async fn require_api_token(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let supplied = request
        .headers()
        .get("X-SW-Token")
        .and_then(|value| value.to_str().ok());
    if supplied == Some(state.api_token.as_str()) {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({"detail": "无效或缺失的本地 API 令牌"})),
        )
            .into_response()
    }
}

async fn validate_loopback_request(
    request: Request,
    next: Next,
    expected_host: &str,
    expected_origin: &str,
) -> Response {
    let host_values: Vec<_> = request.headers().get_all(header::HOST).iter().collect();
    let host_ok = host_values.len() == 1
        && host_values[0]
            .to_str()
            .map(|host| host.eq_ignore_ascii_case(expected_host))
            .unwrap_or(false);
    let origin_values: Vec<_> = request.headers().get_all(header::ORIGIN).iter().collect();
    let origin_ok = origin_values.is_empty()
        || (origin_values.len() == 1
            && origin_values[0]
                .to_str()
                .map(|origin| origin.eq_ignore_ascii_case(expected_origin))
                .unwrap_or(false));
    if host_ok && origin_ok {
        next.run(request).await
    } else {
        (
            StatusCode::FORBIDDEN,
            Json(json!({"detail": "仅允许本机回环地址访问"})),
        )
            .into_response()
    }
}

fn app_router(state: Arc<AppState>, port: u16) -> Router {
    let expected_host = format!("127.0.0.1:{port}");
    let expected_origin = format!("http://{expected_host}");
    let api_routes = Router::new()
        .route("/api/status", get(api_status))
        .route("/api/settings/data-dir", post(api_set_data_dir))
        .route("/api/system/elevate", post(api_elevate))
        .route("/api/exporter/install-cert", post(api_install_cert))
        .route("/api/exporter/clean-hosts", post(api_clean_hosts))
        .route("/api/exporter/start", post(api_exporter_start))
        .route("/api/exporter/stop", post(api_exporter_stop))
        .route(
            "/api/exporter/battle-capture/start",
            post(api_battle_capture_start),
        )
        .route(
            "/api/exporter/battle-capture/stop",
            post(api_battle_capture_stop),
        )
        .route("/api/exporter/sync-latest", post(api_sync_latest))
        .route("/api/account", get(api_get_account))
        .route("/api/account/load-file", post(api_load_file))
        .route("/api/account/upload", post(api_upload))
        .route("/api/account/lock", post(api_lock))
        .route(
            "/api/dungeon/plans",
            get(api_get_dungeon_plans).post(api_save_dungeon_plan),
        )
        .route("/api/dungeon/plans/:id", delete(api_delete_dungeon_plan))
        .route("/api/data-files/rename", post(api_rename_data_file))
        .route("/api/data-files/delete", post(api_delete_data_file))
        .route("/api/optimize/single", post(api_optimize_single))
        .route("/api/optimize/multi", post(api_optimize_multi))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_api_token,
        ));

    Router::new()
        .route("/", get(serve_index))
        .route("/api/icon/:filename", get(serve_icon))
        .merge(api_routes)
        .layer(middleware::from_fn(move |request, next| {
            let expected_host = expected_host.clone();
            let expected_origin = expected_origin.clone();
            async move {
                validate_loopback_request(request, next, &expected_host, &expected_origin).await
            }
        }))
        .with_state(state)
}

fn main() {
    let _ = rustls::crypto::ring::default_provider().install_default();

    let dirs = resolve_work_dirs();

    // Auto-load latest.json if already exported!
    let initial_account = {
        let latest = dirs.data.join("latest.json");
        if latest.exists() {
            load_account_file(&latest).ok()
        } else {
            None
        }
    };
    let initial_dungeon_plans = load_plans(&dirs.data.join("dungeon_plans.json"));

    let exporter = Arc::new(ExporterController::new());
    if cleanup_stale_hosts_if_needed() {
        exporter.push_log("启动时检测到残留 hosts 跳转，已自动清理并刷新 DNS。");
    }
    let api_token = generate_api_token();
    let state = Arc::new(AppState {
        root_dir: dirs.root,
        data_dir: dirs.data,
        certs_dir: dirs.certs,
        icons_dir: dirs.icons,
        config_path: dirs.config_path,
        default_root: dirs.default_root,
        data_mode: dirs.mode,
        api_token,
        account: RwLock::new(initial_account),
        dungeon_plans: RwLock::new(initial_dungeon_plans),
        locked_units: RwLock::new(HashSet::new()),
        locked_runes: RwLock::new(HashSet::new()),
        exporter: Arc::clone(&exporter),
        http_client: reqwest::Client::builder()
            .user_agent("SW-Desktop/1.0")
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap(),
        file_validation_cache: FileValidationCache::default(),
    });

    // Bind embedded Axum server on ephemeral 127.0.0.1:0 (zero port conflict!)
    let (tx, rx) = std::sync::mpsc::channel::<u16>();
    let srv_state = Arc::clone(&state);
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to build tokio runtime");
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("failed to bind local ephemeral port");
            let port = listener.local_addr().unwrap().port();
            let app = app_router(srv_state, port);
            let _ = tx.send(port);
            let _ = axum::serve(listener, app).await;
        });
    });

    let port = rx.recv().expect("failed to receive local server port");
    let url = format!("http://127.0.0.1:{port}");

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("魔灵召唤桌面助手 · Steam一键导出 & 符文优化 (Rust)")
        .with_inner_size(LogicalSize::new(1420.0, 900.0))
        .build(&event_loop)
        .expect("failed to create desktop window");

    let _webview = WebViewBuilder::new()
        .with_url(&url)
        .build(&window)
        .expect("failed to create WebView2");

    let cleanup_exp = Arc::clone(&exporter);
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                cleanup_exp.stop();
                *control_flow = ControlFlow::Exit;
            }
            Event::LoopDestroyed => {
                cleanup_exp.stop();
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state(dir: &Path, api_token: &str) -> Arc<AppState> {
        Arc::new(AppState {
            root_dir: dir.to_path_buf(),
            data_dir: dir.to_path_buf(),
            certs_dir: dir.join("certs"),
            icons_dir: dir.join("cache").join("icons"),
            config_path: dir.join("config.json"),
            default_root: dir.to_path_buf(),
            data_mode: "portable".to_string(),
            api_token: api_token.to_string(),
            account: RwLock::new(None),
            dungeon_plans: RwLock::new(Vec::new()),
            locked_units: RwLock::new(HashSet::new()),
            locked_runes: RwLock::new(HashSet::new()),
            exporter: Arc::new(ExporterController::new()),
            http_client: reqwest::Client::new(),
            file_validation_cache: FileValidationCache::default(),
        })
    }

    #[tokio::test]
    async fn api_requires_launch_token_but_icons_remain_public() {
        let dir = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!(
                "sw-desktop-api-auth-test-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        std::fs::create_dir_all(dir.join("cache").join("icons")).unwrap();
        std::fs::write(dir.join("cache").join("icons").join("a.png"), b"icon").unwrap();
        let state = test_state(&dir, "secret-token");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            axum::serve(listener, app_router(state, port))
                .await
                .unwrap();
        });
        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{port}");

        assert_eq!(
            client
                .get(format!("{base}/api/dungeon/plans"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .get(format!("{base}/api/dungeon/plans"))
                .header("X-SW-Token", "wrong-token")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .get(format!("{base}/api/dungeon/plans"))
                .header("X-SW-Token", "secret-token")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert_eq!(
            client
                .get(format!("{base}/api/icon/a.png"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );

        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn loopback_guard_rejects_host_and_origin_rebinding() {
        let dir = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!(
                "sw-desktop-loopback-guard-test-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        std::fs::create_dir_all(&dir).unwrap();
        let state = test_state(&dir, "secret-token");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            axum::serve(listener, app_router(state, port))
                .await
                .unwrap();
        });
        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{port}");
        let origin = format!("{base}");

        assert_eq!(
            client
                .get(format!("{base}/"))
                .header("Host", "evil.example")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            client
                .get(format!("{base}/api/dungeon/plans"))
                .header("X-SW-Token", "secret-token")
                .header("Origin", "https://evil.example")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            client
                .get(format!("{base}/api/dungeon/plans"))
                .header("X-SW-Token", "secret-token")
                .header("Origin", origin)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        let index = client.get(format!("{base}/")).send().await.unwrap();
        assert_eq!(index.status(), StatusCode::OK);
        assert!(index.text().await.unwrap().contains("secret-token"));

        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn embedded_ui_api_helper_sends_launch_token() {
        assert!(INDEX_HTML.contains("new Headers(opts.headers || {})"));
        assert!(INDEX_HTML.contains("headers.set('X-SW-Token', window.SW_API_TOKEN)"));
        assert!(INDEX_HTML.contains("fetch(url, { ...opts, headers })"));
    }

    #[test]
    fn render_index_injects_launch_token() {
        let html = render_index("0123456789abcdef").0;
        assert!(html.contains("window.SW_API_TOKEN = \"0123456789abcdef\""));
        assert!(!html.contains(API_TOKEN_PLACEHOLDER));
    }

    #[test]
    fn api_tokens_are_random_hex_per_launch() {
        let first = generate_api_token();
        let second = generate_api_token();
        assert_eq!(first.len(), 64);
        assert!(first.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_ne!(first, second);
    }

    #[test]
    fn elevation_command_passes_executable_path_through_environment() {
        let exe = Path::new(r"C:\Apps\odd '; Write-Host injected #\SW-Toolkit.exe");
        let command = elevation_command(exe);
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let script = args
            .windows(2)
            .find(|pair| pair[0] == "-Command")
            .map(|pair| pair[1].as_str())
            .unwrap();
        assert_eq!(
            script,
            "Start-Process -FilePath $env:SW_TOOLKIT_EXE -Verb RunAs"
        );
        assert!(!script.contains("Write-Host"));
        let value = command
            .get_envs()
            .find(|(key, _)| *key == "SW_TOOLKIT_EXE")
            .and_then(|(_, value)| value)
            .unwrap();
        assert_eq!(value, exe.as_os_str());
    }

    #[test]
    fn validates_data_filenames() {
        assert_eq!(
            validate_data_filename("history.json").unwrap(),
            "history.json"
        );
        assert!(validate_data_filename("../history.json").is_err());
        assert!(validate_data_filename("history.txt").is_err());
        assert!(validate_data_filename("").is_err());
    }

    #[test]
    fn lists_only_loadable_account_json() {
        let dir = std::env::temp_dir().join(format!(
            "sw-desktop-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("latest.json"), br#"{"unit_list":[]}"#).unwrap();
        std::fs::write(dir.join("history.json"), br#"{"unit_list":[]}"#).unwrap();
        std::fs::write(dir.join("invalid.json"), b"{}").unwrap();
        std::fs::write(dir.join("broken.json"), b"not-json").unwrap();
        std::fs::write(dir.join("notes.txt"), b"ignore").unwrap();
        let cache = FileValidationCache::default();
        let files = list_data_files(&dir, &cache);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].name, "latest.json");
        assert!(files[0].is_latest);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_round_trip_preserves_custom_data_dir() {
        let dir = std::env::temp_dir().join(format!(
            "sw-desktop-config-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        let custom = dir.join("custom-data");
        write_config(
            &path,
            &AppConfig {
                data_dir: Some(custom.clone()),
            },
        )
        .unwrap();
        let loaded = read_config(&path);
        assert_eq!(loaded.data_dir, Some(custom));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn config_replacement_failure_preserves_destination_and_cleans_temp() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!(
                "sw-desktop-atomic-config-test-{}",
                std::process::id()
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        std::fs::write(&path, br#"{"data_dir":"old"}"#).unwrap();
        let locked = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();

        let result = write_config(&path, &AppConfig::default());

        assert!(result.is_err());
        drop(locked);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            r#"{"data_dir":"old"}"#
        );
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name() != "config.json")
            .count();
        assert_eq!(leftovers, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reload_latest_account_updates_in_memory_account() {
        let dir = std::env::temp_dir().join(format!(
            "sw-desktop-reload-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("latest.json"), br#"{"unit_list":[]}"#).unwrap();
        let state = Arc::new(AppState {
            root_dir: dir.clone(),
            data_dir: dir.clone(),
            certs_dir: dir.join("certs"),
            icons_dir: dir.join("cache").join("icons"),
            config_path: dir.join("config.json"),
            default_root: dir.clone(),
            data_mode: "portable".to_string(),
            api_token: "test-token".to_string(),
            account: RwLock::new(None),
            dungeon_plans: RwLock::new(Vec::new()),
            locked_units: RwLock::new(HashSet::new()),
            locked_runes: RwLock::new(HashSet::new()),
            exporter: Arc::new(ExporterController::new()),
            http_client: reqwest::Client::new(),
            file_validation_cache: FileValidationCache::default(),
        });

        let summary = reload_latest_account(&state).unwrap();
        assert_eq!(summary.monster_count, 0);
        assert!(state.account.read().unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn path_equality_normalizes_dotdot_aliases_for_missing_targets() {
        let dir = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!("sw-desktop-path-alias-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("source")).unwrap();

        let alias = dir.join("missing").join("..").join("source").join("future");
        let expected = dir.join("source").join("future");
        assert!(!alias.exists());
        assert!(paths_equal(&expected, &alias));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_rejects_nested_dotdot_target_without_deleting_active_data() {
        let dir = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!(
                "sw-desktop-nested-alias-test-{}",
                std::process::id()
            ));
        let _ = std::fs::remove_dir_all(&dir);
        let source = dir.join("source");
        std::fs::create_dir_all(source.join("data")).unwrap();
        std::fs::write(source.join("data").join("latest.json"), b"{}").unwrap();
        let target = dir.join("missing").join("..").join("source").join("nested");

        let result = migrate_work_data(&source, &target, "move");

        assert!(result.is_err());
        assert_eq!(
            std::fs::read(source.join("data").join("latest.json")).unwrap(),
            b"{}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_copies_and_moves_work_directories() {
        let dir = std::env::temp_dir().join(format!(
            "sw-desktop-migrate-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let source = dir.join("source");
        let copy_target = dir.join("copy");
        let move_target = dir.join("move");
        std::fs::create_dir_all(source.join("data")).unwrap();
        std::fs::create_dir_all(source.join("certs")).unwrap();
        std::fs::create_dir_all(source.join("cache").join("icons")).unwrap();
        std::fs::write(source.join("data").join("latest.json"), b"{}").unwrap();
        std::fs::write(source.join("certs").join("cert.pem"), b"cert").unwrap();
        std::fs::write(source.join("cache").join("icons").join("a.png"), b"icon").unwrap();

        migrate_work_data(&source, &copy_target, "copy").unwrap();
        assert!(copy_target.join("data").join("latest.json").exists());
        assert!(copy_target.join("certs").join("cert.pem").exists());
        assert!(copy_target
            .join("cache")
            .join("icons")
            .join("a.png")
            .exists());
        assert!(source.join("data").join("latest.json").exists());

        migrate_work_data(&source, &move_target, "move").unwrap();
        assert!(move_target.join("data").join("latest.json").exists());
        assert!(!source.join("data").exists());
        assert!(!source.join("certs").exists());
        assert!(!source.join("cache").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
