use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("剪贴板暂时被占用，请稍后重试")]
    ClipboardBusy,

    #[error("无法读取剪贴板内容")]
    ClipboardRead,

    #[error("目标窗口权限较高，无法自动操作")]
    ElevatedTarget,

    #[error("内容过长（超过 256KB）")]
    TooLarge,

    #[error("热键 {0} 已被其他程序占用")]
    HotkeyConflict(String),

    #[error("热键注册失败，请尝试更换")]
    HotkeyRegisterFailed,

    /// 热键可用性探测失败（探测环境不可用，非「被占用」）
    #[error("{0}")]
    HotkeyProbeFailed(String),

    #[error("数据库操作失败")]
    Storage(String),

    #[error("设置值不合法")]
    SettingsInvalid(String),

    #[error("截图失败，请查看日志后重试")]
    ScreenshotCapture,

    #[error("当前桌面环境不支持截图，请切换到 X11 会话或使用系统截图工具")]
    ScreenshotUnsupported,

    #[error("截图数据过大，无法处理")]
    ScreenshotTooLarge,

    #[error("保存截图失败：{0}")]
    ScreenshotSaveFailed(String),

    #[error("贴图失败：{0}")]
    PinCreateFailed(String),

    #[error("导出命令失败：{0}")]
    CommandsExportFailed(String),

    #[error("导入命令失败：{0}")]
    CommandsImportFailed(String),

    #[error("{0}")]
    LaunchFailed(String),

    #[error("发生内部错误，请查看日志")]
    Internal(String),
}

impl From<tauri::Error> for AppError {
    fn from(err: tauri::Error) -> Self {
        AppError::Internal(err.to_string())
    }
}

#[cfg(target_os = "windows")]
impl From<windows::core::Error> for AppError {
    fn from(err: windows::core::Error) -> Self {
        AppError::Internal(err.to_string())
    }
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let (code, message) = match self {
            AppError::ClipboardBusy => ("clipboard.busy", self.to_string()),
            AppError::ClipboardRead => ("clipboard.read_failed", self.to_string()),
            AppError::ElevatedTarget => ("focus.elevated_target", self.to_string()),
            AppError::TooLarge => ("content.too_large", self.to_string()),
            AppError::HotkeyConflict(key) => {
                ("hotkey.conflict", format!("热键 {} 已被其他程序占用", key))
            }
            AppError::HotkeyRegisterFailed => ("hotkey.register_failed", self.to_string()),
            AppError::HotkeyProbeFailed(reason) => ("hotkey.probe_failed", reason.clone()),
            AppError::Storage(_) => ("storage.error", self.to_string()),
            AppError::SettingsInvalid(reason) => {
                ("settings.invalid", format!("设置不合法：{}", reason))
            }
            AppError::ScreenshotCapture => ("screenshot.capture_failed", self.to_string()),
            AppError::ScreenshotUnsupported => ("screenshot.unsupported", self.to_string()),
            AppError::ScreenshotTooLarge => ("screenshot.too_large", self.to_string()),
            AppError::ScreenshotSaveFailed(_) => ("screenshot.save_failed", self.to_string()),
            AppError::PinCreateFailed(_) => ("pin.create_failed", self.to_string()),
            AppError::CommandsExportFailed(_) => ("commands.export_failed", self.to_string()),
            AppError::CommandsImportFailed(_) => ("commands.import_failed", self.to_string()),
            AppError::LaunchFailed(reason) => ("launcher.launch_failed", reason.clone()),
            AppError::Internal(_) => ("internal", self.to_string()),
        };

        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("AppError", 2)?;
        state.serialize_field("code", code)?;
        state.serialize_field("message", &message)?;
        state.end()
    }
}
