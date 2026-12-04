mod config;
mod ui_state;

use std::io;
use std::path::PathBuf;

#[cfg(not(target_os = "android"))]
use std::fs;

#[cfg(not(target_os = "android"))]
use directories::ProjectDirs;

// 以下目录常量与迁移逻辑只服务桌面（`ProjectDirs` 在 Android 恒为 None，
// 数据目录由 `android_main` 注入）。Android 上保留会触发 dead_code 告警。
#[cfg(not(target_os = "android"))]
const QUALIFIER: &str = "com";
#[cfg(not(target_os = "android"))]
const ORGANIZATION: &str = "PenguinBMDevs";
#[cfg(not(target_os = "android"))]
const APPLICATION: &str = "lumino";

/// 旧组织名（buickmeow），用于迁移旧版配置文件
#[cfg(not(target_os = "android"))]
const OLD_ORGANIZATION: &str = "buickmeow";

#[derive(Debug)]
pub struct Storage {
    pub config: config::ConfigWrapper,
    pub ui_state: ui_state::UiStateWrapper,
}

/// 将整个配置目录从旧路径迁移到新路径
///
/// 检查 `com.buickmeow.lumino` 是否存在且 `com.PenguinBMDevs.lumino` 尚不存在，
/// 若成立则完整复制所有旧配置文件到新路径，然后删除旧目录。
///
/// Android 没有 `ProjectDirs`，也没有"旧版桌面目录"要迁移。
#[cfg(not(target_os = "android"))]
fn migrate_old_dir() {
    let old_dirs = match ProjectDirs::from(QUALIFIER, OLD_ORGANIZATION, APPLICATION) {
        Some(d) => d,
        None => return,
    };
    let new_dirs = match ProjectDirs::from(QUALIFIER, ORGANIZATION, APPLICATION) {
        Some(d) => d,
        None => return,
    };

    let old_config = old_dirs.config_dir();
    let new_config = new_dirs.config_dir();
    let old_pref = old_dirs.preference_dir();
    let new_pref = new_dirs.preference_dir();

    // 旧目录不存在 → 无需迁移
    if !old_config.exists() && !old_pref.exists() {
        return;
    }
    // 新目录已存在 → 用户可能已经手动创建或之前迁移过，跳过
    if new_config.exists() {
        tracing::debug!("新配置目录已存在，跳过迁移");
        return;
    }

    tracing::info!(
        "检测到旧版配置目录 ({:?}), 迁移到新目录 ({:?})",
        old_config,
        new_config
    );

    // 迁移 config 目录
    if old_config.exists() {
        if let Err(e) = copy_dir(old_config, new_config) {
            tracing::warn!("配置文件迁移失败: {}", e);
        } else {
            tracing::info!("配置文件目录迁移完成, 清理旧目录");
            let _ = fs::remove_dir_all(old_config);
        }
    }

    // 迁移 preference 目录（可能包含 ui_state.json）
    if old_pref.exists() {
        if let Err(e) = copy_dir(old_pref, new_pref) {
            tracing::warn!("偏好设置文件迁移失败: {}", e);
        } else {
            let _ = fs::remove_dir_all(old_pref);
        }
    }
}

/// 递归复制目录内容（仅桌面旧目录迁移使用）
#[cfg(not(target_os = "android"))]
fn copy_dir(src: &std::path::Path, dst: &std::path::Path) -> io::Result<()> {
    if !dst.exists() {
        fs::create_dir_all(dst)?;
    }
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let src_path = entry.path();
        let file_name = entry.file_name();
        let dst_path = dst.join(&file_name);

        if file_type.is_dir() {
            copy_dir(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

/// Android 应用私有数据目录（`/data/data/<pkg>/files`）。
///
/// 由 `android_main` 在启动最早处注入（`AndroidApp::internal_data_path()`）。
/// 为什么必须注入：Android 上没有 `$HOME` / XDG，`directories` 的 `ProjectDirs::from()`
/// 恒为 `None`（`dirs-sys` 对 android 的 fallback 显式返回 None），不注入的话
/// `Storage::new()` 直接 `Err(NotFound)`，进程在启动第一步就退出。
#[cfg(target_os = "android")]
static ANDROID_DATA_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// 注入 Android 应用私有数据目录（幂等；重复调用忽略）。
#[cfg(target_os = "android")]
pub(crate) fn set_android_data_dir(dir: std::path::PathBuf) {
    let _ = ANDROID_DATA_DIR.set(dir);
}

/// 获取应用程序配置目录路径
pub fn config_dir() -> PathBuf {
    #[cfg(target_os = "android")]
    {
        // cfg 剥离后本块即函数尾表达式，不需要（也不应写）`return`
        ANDROID_DATA_DIR
            .get()
            .cloned()
            .unwrap_or_else(|| PathBuf::from("."))
    }

    #[cfg(not(target_os = "android"))]
    {
        ProjectDirs::from(QUALIFIER, ORGANIZATION, APPLICATION)
            .map(|d| d.config_dir().to_owned())
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

/// 当前 Unix 时间戳（秒）；系统时钟早于 epoch（异常）时返回 `None`。
///
/// GPU 检测缓存 TTL 把 `None` 解释为"时间不可信"：调用方一律按缓存过期处理，
/// 宁可多检一次也不漏检。
pub(crate) fn now_unix_secs() -> Option<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_secs())
}

// 存储系统，存一些配置文件和状态文件
impl Storage {
    // 创建一个新的存储系统
    pub fn new() -> io::Result<Self> {
        #[cfg(target_os = "android")]
        {
            // Android：唯一可写的稳定目录是应用私有数据目录（内部存储）。
            // 不做旧目录迁移（桌面路径在 android 上不存在）。
            let data = ANDROID_DATA_DIR.get().cloned().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "Android 数据目录未注入（android_main 未调用 set_android_data_dir）",
                )
            })?;

            let config = data.join("config");
            let preference = data.join("preference");

            // cfg 剥离后本块即函数尾表达式，不需要（也不应写）`return`
            Ok(Self {
                config: config::ConfigWrapper::new(config.join("config.json"))?,
                ui_state: ui_state::UiStateWrapper::new(preference.join("ui_state.json")),
            })
        }

        #[cfg(not(target_os = "android"))]
        {
            // 先尝试从旧版目录迁移配置文件
            migrate_old_dir();

            let dirs = ProjectDirs::from(QUALIFIER, ORGANIZATION, APPLICATION)
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "无法创建项目目录"))?;

            // 创建配置文件目录
            let config = dirs.config_dir().to_owned();
            // 创建偏好设置目录
            let preference = dirs.preference_dir().to_owned();

            Ok(Self {
                // 成功
                config: config::ConfigWrapper::new(config.join("config.json"))?,
                ui_state: ui_state::UiStateWrapper::new(preference.join("ui_state.json")),
            })
        }
    }

    /// 持久化 GPU 检测缓存（指纹 + 结果 + 检测时刻），并补写"已初始化"标记。
    ///
    /// 全新安装首次运行后调用：把 `gpu_warning_suppressed` 从 `None` 固化为
    /// `Some(false)`，避免下一次启动被误判为旧版配置而静默。
    ///
    /// `gpu_last_check_time` 记录本次完整检测的时刻（Unix 秒），供启动门控做 TTL 判定；
    /// 系统时钟异常时写 `None`，等价于"无时间戳"，下次启动按缓存过期处理。
    pub fn persist_gpu_check_cache(
        &mut self,
        fingerprint: Option<&str>,
        passed: bool,
    ) -> io::Result<()> {
        self.config.patch(|c| {
            c.ui.gpu_last_fingerprint = fingerprint.map(str::to_string);
            c.ui.gpu_last_passed = Some(passed);
            c.ui.gpu_last_check_time = now_unix_secs();
            if c.ui.gpu_warning_suppressed.is_none() {
                c.ui.gpu_warning_suppressed = Some(false);
            }
        });
        self.config.save()
    }

    /// 设置"不再提示"抑制状态并立即落盘
    pub fn set_gpu_warning_suppressed(&mut self, suppressed: bool) -> io::Result<()> {
        self.config
            .patch(|c| c.ui.gpu_warning_suppressed = Some(suppressed));
        self.config.save()
    }
}
