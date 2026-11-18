//! Works around WebKitGTK crashing on NVIDIA under Wayland (D70).
//!
//! WebKitGTK's DMA-BUF renderer and the NVIDIA proprietary driver's explicit
//! sync (`linux-drm-syncobj-v1`) disagree, and the compositor drops the
//! connection: `Error 71 (Protocol error) dispatching to Wayland display`.
//! Upstream: tauri-apps/tauri#10702, #14924.

use std::env;
use std::path::Path;

/// Present only when the NVIDIA proprietary kernel module is loaded.
const NVIDIA_DRIVER_VERSION: &str = "/proc/driver/nvidia/version";

/// Sets the WebKitGTK and NVIDIA environment variables before the webview
/// starts.
///
/// `LETEO_DISABLE_GPU=1` forces software rendering on any host. Otherwise, on
/// the NVIDIA proprietary driver, explicit sync is turned off and GPU
/// rendering is kept. A variable the user already set is never overridden.
///
/// Must run before any thread is spawned: `set_var` is not thread-safe.
pub fn configure() {
    if env::var("LETEO_DISABLE_GPU").as_deref() == Ok("1") {
        env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
        eprintln!("[leteo] GPU rendering disabled via LETEO_DISABLE_GPU");
        return;
    }

    if Path::new(NVIDIA_DRIVER_VERSION).exists() {
        for (key, value) in [
            ("GBM_BACKEND", "nvidia-drm"),
            ("__GLX_VENDOR_LIBRARY_NAME", "nvidia"),
            ("__NV_DISABLE_EXPLICIT_SYNC", "1"),
        ] {
            if env::var_os(key).is_none() {
                env::set_var(key, value);
            }
        }
        eprintln!("[leteo] NVIDIA detected: GPU rendering enabled (explicit sync off)");
    }
}
