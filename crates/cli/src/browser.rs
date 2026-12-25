//! Opens a URL in the default browser. The host has its own copy: the crates
//! the two binaries share should not start processes.
use std::io;

#[cfg(windows)]
pub fn open(url: &str) -> io::Result<()> {
    std::process::Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn()
        .map(drop)
}

#[cfg(not(windows))]
pub fn open(_: &str) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}
