//! skein's askpass helper on its own (DESIGN §8). The app uses its own binary in helper mode;
//! this one lets the end-to-end test (`tests/askpass_sshd.rs`) run the same code under a real
//! `ssh` without building the window.

fn main() {
    std::process::exit(skein::askpass::helper_main().unwrap_or(2));
}
