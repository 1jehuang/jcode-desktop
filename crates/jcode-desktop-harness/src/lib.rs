//! Jcode Desktop's harness bridge and its transports, free of GPUI.
//!
//! `jcode-desktop-ui` re-exports these modules at its crate root, so UI code
//! keeps addressing them as `crate::harness`, `crate::platform`, and so on.

#![deny(unsafe_code)]

use std::sync::OnceLock;

pub mod accounts;
pub mod harness;
pub mod managed_cloud;
pub mod managed_cloud_parity;
pub mod platform;
pub mod remote_targets;
pub mod session_delete;
pub mod todo_summary;

static CLIENT_VERSION: OnceLock<&'static str> = OnceLock::new();

/// Probe once on a connection worker, not on the GPUI thread. Rendering is
/// local even when the agent runs on an SSH or managed-cloud machine.
fn supports_inline_html() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        cfg!(target_os = "linux")
            && std::path::Path::new("/usr/bin/Xvfb").is_file()
            && std::process::Command::new("/usr/bin/python3")
                .env_clear()
                .args([
                    "-I",
                    "-c",
                    r#"
import gi
try:
    gi.require_version('WebKit', '6.0')
except ValueError:
    gi.require_version('WebKit2', '4.1')
    gi.require_version('Gtk', '3.0')
    import cairo
else:
    gi.require_version('GdkX11', '4.0')
    import ctypes
    ctypes.CDLL('libXtst.so.6')
"#,
                ])
                .output()
                .is_ok_and(|output| output.status.success())
    })
}

/// Record the Desktop display version reported in SDK client names and the
/// managed-cloud user agent. The UI calls this when each hot-reloaded
/// generation activates, since build metadata lives in the UI's build script.
pub fn set_client_version(version: &'static str) {
    let _ = CLIENT_VERSION.set(version);
}

/// The Desktop version advertised to the runtime and cloud services.
pub fn client_version() -> &'static str {
    CLIENT_VERSION
        .get()
        .copied()
        .unwrap_or(env!("CARGO_PKG_VERSION"))
}

/// Construct a completion for fixtures and demo sessions using the legacy wire
/// shape. New SDKs default optional completion metadata when it is absent.
pub fn synthetic_turn_done(session_id: &str) -> jcode_sdk::ApiEvent {
    serde_json::from_value(serde_json::json!({"ev": "turn_done", "session_id": session_id}))
        .expect("valid synthetic turn_done event")
}
