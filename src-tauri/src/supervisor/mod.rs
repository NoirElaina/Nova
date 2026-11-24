use std::path::PathBuf;
use tauri::{AppHandle, Manager};
use tracing::{info, warn};

/// 定位桌面端随附的 `nova` 内核可执行文件，不执行任何文件复制、弹窗或注册表修改。
///
/// - 正式发布态：仅从安装包资源目录或可执行文件同级目录定位；
/// - 调试开发态：优先定位 `target/debug` 最新编译产物，避免误用历史打包残留。
pub fn init_desktop_supervisor(app: &AppHandle) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let bin_name = "nova.exe";
    #[cfg(not(target_os = "windows"))]
    let bin_name = "nova";

    let mut candidates = Vec::new();

    if cfg!(debug_assertions) {
        if let Ok(current_exe) = std::env::current_exe() {
            if let Some(parent) = current_exe.parent() {
                candidates.push(parent.join(bin_name));
            }
        }
        candidates.push(PathBuf::from("target").join("debug").join(bin_name));
        candidates.push(PathBuf::from("..").join("target").join("debug").join(bin_name));
        candidates.push(PathBuf::from("target").join("release").join(bin_name));
        candidates.push(PathBuf::from("..").join("target").join("release").join(bin_name));
        if let Ok(resource_dir) = app.path().resource_dir() {
            candidates.push(resource_dir.join("bin").join(bin_name));
        }
    } else {
        if let Ok(resource_dir) = app.path().resource_dir() {
            candidates.push(resource_dir.join("bin").join(bin_name));
        }
        if let Ok(current_exe) = std::env::current_exe() {
            if let Some(parent) = current_exe.parent() {
                candidates.push(parent.join(bin_name));
                candidates.push(parent.join("bin").join(bin_name));
            }
        }
    }

    match candidates.into_iter().find(|p| p.is_file()) {
        Some(cli_path) => {
            info!(path = %cli_path.display(), "Nova CLI 已定位，交由内核通道连接/拉起");
            Some(cli_path)
        }
        None => {
            warn!("未找到可用的 Nova CLI 可执行文件，内核通道不可用");
            None
        }
    }
}
