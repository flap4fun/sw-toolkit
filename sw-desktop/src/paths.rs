use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::exporter::write_file_atomic;

pub(crate) const APP_DIR_NAME: &str = "SW-Toolkit";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct AppConfig {
    #[serde(default)]
    pub data_dir: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedWorkDirs {
    pub root: PathBuf,
    pub data: PathBuf,
    pub certs: PathBuf,
    pub icons: PathBuf,
    pub config_path: PathBuf,
    pub default_root: PathBuf,
    pub mode: String,
}

#[derive(Debug, Clone)]
pub(crate) struct MigrationResult {
    pub source_root: PathBuf,
    pub target_root: PathBuf,
    pub cleanup_required: bool,
    pub migrated_subdirs: Vec<&'static str>,
}

pub(crate) fn executable_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub(crate) fn installed_default_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(executable_dir)
        .join(APP_DIR_NAME)
}

fn portable_root(exe_dir: &Path) -> Option<PathBuf> {
    if exe_dir.join("runtime").is_dir() {
        Some(exe_dir.join("runtime"))
    } else if exe_dir.join("data").is_dir() || exe_dir.join("portable.flag").exists() {
        Some(exe_dir.to_path_buf())
    } else {
        None
    }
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

pub(crate) fn read_config(path: &Path) -> AppConfig {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub(crate) fn write_config(path: &Path, config: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("创建配置目录失败: {error}"))?;
    }
    let text =
        serde_json::to_string_pretty(config).map_err(|error| format!("序列化配置失败: {error}"))?;
    write_file_atomic(path, text.as_bytes()).map_err(|error| format!("保存配置失败: {error}"))
}

fn ensure_work_subdirs(root: &Path) -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let data = root.join("data");
    let certs = root.join("certs");
    let icons = root.join("cache").join("icons");
    std::fs::create_dir_all(&data).map_err(|error| format!("创建数据目录失败: {error}"))?;
    std::fs::create_dir_all(&certs).map_err(|error| format!("创建证书目录失败: {error}"))?;
    std::fs::create_dir_all(&icons).map_err(|error| format!("创建缓存目录失败: {error}"))?;
    Ok((data, certs, icons))
}

pub(crate) fn resolve_work_dirs() -> ResolvedWorkDirs {
    let exe_dir = executable_dir();
    let portable_root = portable_root(&exe_dir);
    let portable = portable_root.is_some();
    let config_path = config_path_for_mode(&exe_dir, portable);
    let config = read_config(&config_path);
    let default_root = portable_root.unwrap_or_else(installed_default_root);
    let env_data_dir = std::env::var_os("SW_TOOLKIT_DATA_DIR")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty());
    let (root, mode) =
        match env_data_dir.or(config.data_dir.filter(|path| !path.as_os_str().is_empty())) {
            Some(custom) => (custom, "custom".to_string()),
            None => (
                default_root.clone(),
                if portable { "portable" } else { "installed" }.to_string(),
            ),
        };
    let (data, certs, icons) = ensure_work_subdirs(&root)
        .unwrap_or_else(|error| panic!("无法初始化数据目录 {}: {error}", root.display()));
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

pub(crate) fn normalized_path(path: &Path) -> PathBuf {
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

fn os_str_eq(left: &std::ffi::OsStr, right: &std::ffi::OsStr) -> bool {
    #[cfg(windows)]
    {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn path_components_equal(left: Component<'_>, right: Component<'_>) -> bool {
    match (left, right) {
        (Component::Prefix(left), Component::Prefix(right)) => {
            os_str_eq(left.as_os_str(), right.as_os_str())
        }
        (Component::RootDir, Component::RootDir)
        | (Component::CurDir, Component::CurDir)
        | (Component::ParentDir, Component::ParentDir) => true,
        (Component::Normal(left), Component::Normal(right)) => os_str_eq(left, right),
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

pub(crate) fn paths_overlap(left: &Path, right: &Path) -> bool {
    let left = normalized_path(left);
    let right = normalized_path(right);
    path_starts_with(&left, &right) || path_starts_with(&right, &left)
}

pub(crate) fn paths_equal(left: &Path, right: &Path) -> bool {
    let left = normalized_path(left);
    let right = normalized_path(right);
    path_starts_with(&left, &right) && path_starts_with(&right, &left)
}

fn copy_dir_contents(source: &Path, target: &Path) -> Result<(), String> {
    if !source.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(target).map_err(|error| format!("创建目标目录失败: {error}"))?;
    let entries = std::fs::read_dir(source).map_err(|error| format!("读取目录失败: {error}"))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("读取目录项失败: {error}"))?;
        let source_path = entry.path();
        let target_path = target.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|error| format!("读取文件类型失败: {error}"))?;
        if file_type.is_dir() {
            copy_dir_contents(&source_path, &target_path)?;
        } else if file_type.is_file() {
            std::fs::copy(&source_path, &target_path)
                .map_err(|error| format!("复制文件失败 {}: {error}", source_path.display()))?;
        }
    }
    Ok(())
}

fn validate_copied_tree(source: &Path, target: &Path) -> Result<usize, String> {
    let metadata = std::fs::metadata(target)
        .map_err(|error| format!("校验目标目录失败 {}: {error}", target.display()))?;
    if !metadata.is_dir() {
        return Err(format!("迁移目标不是目录: {}", target.display()));
    }
    let mut file_count = 0;
    let entries = std::fs::read_dir(source).map_err(|error| format!("读取源目录失败: {error}"))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("读取源目录项失败: {error}"))?;
        let source_path = entry.path();
        let target_path = target.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|error| format!("读取源文件类型失败: {error}"))?;
        if file_type.is_dir() {
            file_count += validate_copied_tree(&source_path, &target_path)?;
        } else if file_type.is_file() {
            let source_meta = std::fs::metadata(&source_path)
                .map_err(|error| format!("读取源文件失败: {error}"))?;
            let target_meta = std::fs::metadata(&target_path)
                .map_err(|error| format!("迁移后缺少文件 {}: {error}", target_path.display()))?;
            if source_meta.len() != target_meta.len() {
                return Err(format!("迁移后文件大小不一致: {}", target_path.display()));
            }
            if target_path
                .extension()
                .and_then(|extension| extension.to_str())
                .map(|extension| extension.eq_ignore_ascii_case("json"))
                .unwrap_or(false)
            {
                let text = std::fs::read_to_string(&target_path)
                    .map_err(|error| format!("读取迁移 JSON 失败: {error}"))?;
                serde_json::from_str::<serde_json::Value>(&text).map_err(|error| {
                    format!("迁移后 JSON 校验失败 {}: {error}", target_path.display())
                })?;
            }
            file_count += 1;
        }
    }
    Ok(file_count)
}

fn create_staging_dir(target_root: &Path) -> Result<PathBuf, String> {
    let parent = target_root
        .parent()
        .ok_or_else(|| "目标数据目录没有父目录".to_string())?;
    std::fs::create_dir_all(parent).map_err(|error| format!("创建目标父目录失败: {error}"))?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for sequence in 0..128 {
        let staging = parent.join(format!(
            ".sw-toolkit-migration-{}-{nonce}-{sequence}",
            std::process::id()
        ));
        match std::fs::create_dir(&staging) {
            Ok(()) => return Ok(staging),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("创建迁移暂存目录失败: {error}")),
        }
    }
    Err("无法创建唯一的迁移暂存目录".to_string())
}

fn ensure_target_subdir_available(target: &Path) -> Result<(), String> {
    if !target.exists() {
        return Ok(());
    }
    let metadata =
        std::fs::metadata(target).map_err(|error| format!("读取目标目录失败: {error}"))?;
    if !metadata.is_dir() {
        return Err(format!("目标路径已存在且不是目录: {}", target.display()));
    }
    let mut entries =
        std::fs::read_dir(target).map_err(|error| format!("读取目标目录失败: {error}"))?;
    if entries.next().is_some() {
        return Err(format!("目标目录已存在且非空: {}", target.display()));
    }
    Ok(())
}

pub(crate) fn migrate_work_data(
    source_root: &Path,
    target_root: &Path,
    mode: &str,
) -> Result<MigrationResult, String> {
    if mode != "copy" && mode != "move" {
        return Err("迁移模式只能是 copy 或 move".to_string());
    }
    let source_root = normalized_path(source_root);
    let target_root = normalized_path(target_root);
    if paths_equal(&source_root, &target_root) {
        return Ok(MigrationResult {
            source_root,
            target_root,
            cleanup_required: false,
            migrated_subdirs: Vec::new(),
        });
    }
    if paths_overlap(&source_root, &target_root) {
        return Err("新数据目录不能与当前数据目录互相包含".to_string());
    }

    let migrated_subdirs = vec!["data", "certs"];
    for subdir in &migrated_subdirs {
        if source_root.join(subdir).exists() {
            ensure_target_subdir_available(&target_root.join(subdir))?;
        }
    }

    let staging = create_staging_dir(&target_root)?;
    let commit_result = (|| {
        for subdir in &migrated_subdirs {
            let source = source_root.join(subdir);
            if !source.exists() {
                continue;
            }
            let staged = staging.join(subdir);
            copy_dir_contents(&source, &staged)?;
            validate_copied_tree(&source, &staged)?;
        }

        std::fs::create_dir_all(&target_root)
            .map_err(|error| format!("创建目标目录失败: {error}"))?;
        let mut committed = Vec::new();
        for subdir in &migrated_subdirs {
            let staged = staging.join(subdir);
            if !staged.exists() {
                continue;
            }
            let target = target_root.join(subdir);
            if target.exists() {
                std::fs::remove_dir(&target)
                    .map_err(|error| format!("清理空目标目录失败: {error}"))?;
            }
            if let Err(error) = std::fs::rename(&staged, &target) {
                for committed_path in committed {
                    let _ = std::fs::remove_dir_all(committed_path);
                }
                return Err(format!("提交迁移目录失败 {}: {error}", target.display()));
            }
            committed.push(target);
        }
        Ok(())
    })();

    if let Err(error) = commit_result {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }
    let _ = std::fs::remove_dir_all(&staging);

    Ok(MigrationResult {
        source_root,
        target_root,
        cleanup_required: mode == "move",
        migrated_subdirs,
    })
}

pub(crate) fn rollback_migration(result: &MigrationResult) -> Result<(), String> {
    for subdir in &result.migrated_subdirs {
        let target = result.target_root.join(subdir);
        if target.exists() {
            std::fs::remove_dir_all(&target)
                .map_err(|error| format!("回滚迁移目录失败 {}: {error}", target.display()))?;
        }
    }
    Ok(())
}

pub(crate) fn cleanup_migrated_work_data(result: &MigrationResult) -> Result<(), String> {
    if !result.cleanup_required {
        return Ok(());
    }
    for subdir in &result.migrated_subdirs {
        let source = result.source_root.join(subdir);
        let target = result.target_root.join(subdir);
        if !source.exists() {
            continue;
        }
        if !target.is_dir() {
            return Err(format!(
                "目标目录不存在，拒绝删除源目录: {}",
                target.display()
            ));
        }
        std::fs::remove_dir_all(&source)
            .map_err(|error| format!("清理旧数据目录失败 {}: {error}", source.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_test_dir(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("sw-desktop-{label}-{}-{nonce}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        path
    }

    #[test]
    fn migration_commits_before_cleanup_and_skips_cache() {
        let dir = unique_test_dir("migration");
        let source = dir.join("source");
        let target = dir.join("target");
        std::fs::create_dir_all(source.join("data")).unwrap();
        std::fs::create_dir_all(source.join("certs")).unwrap();
        std::fs::create_dir_all(source.join("cache").join("icons")).unwrap();
        std::fs::write(source.join("data").join("latest.json"), b"{}").unwrap();
        std::fs::write(source.join("certs").join("cert.pem"), b"cert").unwrap();
        std::fs::write(source.join("cache").join("icons").join("a.png"), b"icon").unwrap();

        let result = migrate_work_data(&source, &target, "move").unwrap();

        assert!(target.join("data").join("latest.json").exists());
        assert!(target.join("certs").join("cert.pem").exists());
        assert!(!target.join("cache").exists());
        assert!(source.join("data").join("latest.json").exists());
        assert!(source.join("certs").join("cert.pem").exists());

        cleanup_migrated_work_data(&result).unwrap();
        assert!(!source.join("data").exists());
        assert!(!source.join("certs").exists());
        assert!(source.join("cache").join("icons").join("a.png").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_rejects_invalid_json_without_touching_source() {
        let dir = unique_test_dir("migration-json");
        let source = dir.join("source");
        let target = dir.join("target");
        std::fs::create_dir_all(source.join("data")).unwrap();
        std::fs::write(source.join("data").join("broken.json"), b"not-json").unwrap();

        let result = migrate_work_data(&source, &target, "copy");

        assert!(result.is_err());
        assert_eq!(
            std::fs::read(source.join("data").join("broken.json")).unwrap(),
            b"not-json"
        );
        assert!(!target.join("data").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_rejects_nonempty_target_without_overwriting() {
        let dir = unique_test_dir("migration-conflict");
        let source = dir.join("source");
        let target = dir.join("target");
        std::fs::create_dir_all(source.join("data")).unwrap();
        std::fs::create_dir_all(target.join("data")).unwrap();
        std::fs::write(source.join("data").join("latest.json"), b"{}").unwrap();
        std::fs::write(target.join("data").join("keep.json"), b"keep").unwrap();

        let result = migrate_work_data(&source, &target, "copy");

        assert!(result.is_err());
        assert_eq!(
            std::fs::read(target.join("data").join("keep.json")).unwrap(),
            b"keep"
        );
        assert!(source.join("data").join("latest.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
