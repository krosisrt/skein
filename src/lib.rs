//! skein core crate: everything that does not need a window (docs/DESIGN.md §3).
//!
//! Testable on its own; the GUI crate in `src-tauri/` depends on it. M0 holds only the
//! module skeleton; each module's first content arrives with its milestone (§14).

pub mod askpass;
pub mod connect;
pub mod control;
pub mod ftp;
pub mod localpath;
pub mod logging;
pub mod macros;
pub mod pty;
pub mod rules;
pub mod schemes;
pub mod secrets;
pub mod settings;
pub mod sftp;
pub mod sshconfig;
pub mod store;
pub mod tunnels;

/// The crate version, shown in the window and written into each log header (§10).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_set() {
        assert!(!super::VERSION.is_empty());
    }
}
