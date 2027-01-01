//! ETAP MYS tahta ajanı kütüphane modülleri.

pub mod break_board;
pub mod config;
pub mod device_control;
pub mod discovery;
pub mod embedded_vnc;
pub mod exit_auth;
pub mod file_receiver;
pub mod lockscreen;
pub mod network;
pub mod popup_runner;
pub mod screenshot;
pub mod session;
pub mod startup;
pub mod tray;
pub mod tray_ipc;
pub mod updater;
pub mod vnc_tunnel;
pub mod voice_player;
pub mod ws_client;

pub use config::AgentConfig;
pub use popup_runner::{AnnouncementQueue, PopupRunner, ProcessPopupRunner};
pub use session::{detect_session, SessionInfo};
pub use ws_client::{backoff_delay, run_agent};
