//! Engine for Offsite. The command-line program and the menu bar app are
//! thin layers over this library.
#[cfg(feature = "phone")]
pub mod backupdir;
pub mod config;
pub mod discover;
#[cfg(feature = "native-drive")]
pub mod crypt;
#[cfg(feature = "native-drive")]
pub mod gdrive;
pub mod drives;
pub mod error;
pub mod home;
#[cfg(feature = "phone")]
pub mod idevice_phone;
pub mod ignore;
pub mod items;
pub mod lock;
pub mod mirror;
#[cfg(feature = "phone")]
pub mod phone;
pub mod progress;
pub mod runner;
#[cfg(feature = "launchd")]
pub mod schedule;
pub mod secrets;
pub mod store;
pub mod sync;
#[cfg(feature = "phone")]
pub mod upload;
#[cfg(feature = "phone")]
pub mod whatsapp;

pub use error::{Error, Result};
pub use home::Home;
