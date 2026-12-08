//! Engine for Offsite. The command-line program and the menu bar app are
//! thin layers over this library.
pub mod backupdir;
pub mod config;
pub mod drives;
pub mod error;
pub mod home;
pub mod idevice_phone;
pub mod ignore;
pub mod items;
pub mod lock;
pub mod mirror;
pub mod phone;
pub mod progress;
pub mod runner;
pub mod schedule;
pub mod secrets;
pub mod store;
pub mod sync;
pub mod upload;
pub mod whatsapp;

pub use error::{Error, Result};
pub use home::Home;
