pub mod alert_client;
pub mod asset_cache;
pub mod backend_loader;
pub mod backend_manager;
pub mod plugin_settings;
pub mod queue;
pub mod slobs_ui_patcher;

use parking_lot::RwLock;

pub const LOG_ERROR: i32 = 100;
pub const LOG_WARNING: i32 = 200;
pub const LOG_INFO: i32 = 300;

static LOGGER: RwLock<Option<fn(i32, &str)>> = RwLock::new(None);

pub fn set_logger(logger: fn(i32, &str)) {
    *LOGGER.write() = Some(logger);
}

pub fn log_msg(level: i32, msg: &str) {
    if let Some(f) = *LOGGER.read() {
        f(level, msg);
    }
}
