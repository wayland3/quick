pub mod appindex;
pub mod calc;
pub mod clipboard;
pub mod commands;
pub mod commands_io;
pub mod convert_session;
pub mod custom_commands;
pub mod hotkey;
pub mod jsondetail;
pub mod launcher_cache;
pub mod logging;
pub mod notify;
pub mod paste;
pub mod pin;
pub mod query;
pub mod ranking;
pub mod retention;
pub mod screenshot;
pub mod selection;
pub mod settings_cache;
pub mod storage;
pub mod thumbnail;
pub mod translate;
pub mod tray;
pub mod window;

// 业务逻辑层：storage、search、ranking、hotkey、config、tray、window
// 不直接调用 Win32，通过 platform 模块
