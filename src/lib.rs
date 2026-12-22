#[cfg(any(test, not(target_os = "linux")))]
mod audio_resampler;
mod keyboard;
/// cbindgen:ignore
pub mod platform;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use platform::{
    clip_cursor, get_cursor, get_cursor_data, get_cursor_pos, get_focused_display,
    set_cursor_pos, start_os_service,
};
#[cfg(not(any(target_os = "ios")))]
/// cbindgen:ignore
mod server;
#[cfg(not(any(target_os = "ios")))]
pub use self::server::*;
mod client;
mod lan;
#[cfg(not(any(target_os = "ios")))]
mod rendezvous_mediator;
#[cfg(not(any(target_os = "ios")))]
pub use self::rendezvous_mediator::*;
/// cbindgen:ignore
pub mod common;
#[cfg(not(any(target_os = "ios")))]
pub mod ipc;
#[cfg(not(any(
    target_os = "android",
    target_os = "ios",
    feature = "flutter"
)))]
pub mod ui;
pub(crate) mod update_metadata;
pub(crate) mod update_hash;
#[cfg(target_os = "macos")]
mod manual_update;
mod version;
pub use version::*;
#[cfg(any(target_os = "android", target_os = "ios", feature = "flutter"))]
mod bridge_generated;
#[cfg(any(target_os = "android", target_os = "ios", feature = "flutter"))]
pub mod flutter;
#[cfg(any(target_os = "android", target_os = "ios", feature = "flutter"))]
pub mod flutter_ffi;
use common::*;
mod auth_2fa;
mod trusted_devices;
#[cfg(not(target_os = "ios"))]
mod clipboard;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod core_main;
mod custom_server;
mod lang;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod port_forward;
mod port_forward_mux;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod tray;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod whiteboard;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod updater;

mod ui_cm_interface;
mod ui_interface;
mod ui_session_interface;

mod hbbs_http;

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub mod clipboard_file;

pub mod privacy_mode;

#[cfg(windows)]
pub mod virtual_display_manager;

mod kcp_stream;

// DRGinfo MEL023E2 - autorizacao experimental.
pub mod drg_authorization;

// DRGinfo MEL023E3.5.2: custodia Windows (sem ativacao automatica).
#[cfg(target_os = "windows")]
mod drg_identity_windows;
#[cfg(windows)]
mod drg_diagnostics_windows;
mod drg_audit_v2;

// DRGinfo MEL023E3.5.3: vinculacao administrativa experimental.
#[cfg(target_os = "windows")]
mod drg_provisioning_windows;

// DRGinfo MEL023E3.5.4: mediador C1 (laboratorio com drg-c1-lab; producao pelo gate).
#[cfg(target_os = "windows")]
mod drg_c1_windows;

// DRGinfo MEL023E3.5.5: negociacao C2 (laboratorio e producao).
#[cfg(target_os = "windows")]
mod drg_c2_windows;

// DRGinfo MEL023E3.5.6: ingresso D1 (laboratorio e producao).
#[cfg(target_os = "windows")]
mod drg_d1_windows;

// DRGinfo producao: sessao de saida executada pelo servico (identidade somente no LocalSystem).
#[cfg(target_os = "windows")]
mod drg_session_windows;

// DRGinfo producao: enrolamento v2 (funcoes puras, sem rede nem Win32).
#[allow(dead_code)]
mod drg_enrolment_v2;

// DRGinfo producao: cliente HTTP do enrolamento v2 (Windows). Exige DRG_PROVISION_ANCHOR_HEX no build.
#[cfg(target_os = "windows")]
mod drg_enrolment_v2_windows;

// DRGinfo producao: orquestracao Windows (identidade, associacao, enrolamento, verificacao).
#[cfg(target_os = "windows")]
mod drg_onboarding_windows;

// DRGinfo producao: gate operacional (fail-closed). Substitui o rendezvous upstream no Windows.
#[cfg(target_os = "windows")]
mod drg_production_windows;

// DRGinfo producao: codigo de associacao de uso unico (ACL SYSTEM + DPAPI do LocalSystem).
#[cfg(target_os = "windows")]
mod drg_association_code_windows;
