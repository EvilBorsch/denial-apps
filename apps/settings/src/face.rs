//! Face unlock: the camera's service and the app that sets a face up come with
//! the device (erhai-face). The face itself is only root's to read.

use std::path::Path;
use std::process::{Command, Stdio};

const SETUP: &str = "/usr/bin/erhai-face-setup";
const STORE: &str = "/var/lib/erhai-face";

pub fn present() -> bool {
    Path::new(SETUP).exists()
}

pub fn enrolled() -> bool {
    std::env::var("USER").is_ok_and(|user| Path::new(STORE).join(format!("{user}.npy")).exists())
}

/// Opens the app that sets up, tests and removes the face.
pub fn open_setup() -> std::io::Result<()> {
    let mut child = Command::new(SETUP).stdin(Stdio::null()).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}
