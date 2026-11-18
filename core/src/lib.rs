//! droiddeck-core: all phone logic shared by the Mac and Fedora apps.
//!
//! The `DroidDeck` object in [`ffi`] is the single entry point for both UIs
//! (Swift via UniFFI, GTK directly).

uniffi::setup_scaffolding!();

pub mod adb;
pub mod apps;
pub mod clipboard;
pub mod db;
pub mod device;
pub mod error;
pub mod ffi;
pub mod files;
#[cfg(all(target_os = "linux", feature = "fuse"))]
pub mod fusefs;
pub mod i18n;
pub mod link;
pub mod mirror;
pub mod mtp;
pub mod phone;
pub mod photos;
pub mod speedtest;
pub mod sync;
pub mod tracker;
pub mod transfers;
pub mod webdav;

pub use error::{CoreError, Result};
pub use ffi::{DroidDeck, EventListener};
