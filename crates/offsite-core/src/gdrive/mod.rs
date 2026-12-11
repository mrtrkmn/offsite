//! Google Drive without rclone, for the App Store build: the API client
//! (`api`, `auth`, `http`) and the backup on top of it.

pub mod api;
pub mod auth;
pub mod http;
pub mod mirror;
