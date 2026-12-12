//! Access tokens from the refresh token the app got at sign-in. The client is
//! Offsite's own (an iOS-type OAuth client), so there is no client secret.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::{Error, Result};

pub const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

pub struct GoogleAuth {
    client_id: String,
    refresh_token: String,
    token_url: String,
    http: reqwest::blocking::Client,
    cached: Mutex<Option<(String, Instant)>>,
}

#[derive(Deserialize)]
struct Granted {
    access_token: String,
    expires_in: u64,
}

#[derive(Deserialize)]
struct Refused {
    error: String,
    #[serde(default)]
    error_description: String,
}

impl GoogleAuth {
    pub fn new(client_id: &str, refresh_token: &str) -> GoogleAuth {
        GoogleAuth {
            client_id: client_id.into(),
            refresh_token: refresh_token.into(),
            token_url: TOKEN_URL.into(),
            http: reqwest::blocking::Client::builder().timeout(Duration::from_secs(30)).build().expect("an HTTP client"),
            cached: Mutex::new(None),
        }
    }

    pub fn with_token_url(mut self, url: &str) -> GoogleAuth {
        self.token_url = url.into();
        self
    }

    /// A current access token, renewed a minute before it runs out. Uploads
    /// side by side wait for one renewal instead of each asking for one.
    pub fn access_token(&self) -> Result<String> {
        let mut cached = self.cached.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((token, until)) = cached.as_ref() {
            if Instant::now() + Duration::from_secs(60) < *until {
                return Ok(token.clone());
            }
        }
        if self.refresh_token.is_empty() || self.client_id.is_empty() {
            return Err(Error::SignInNeeded("not signed in".into()));
        }
        let form = [("client_id", self.client_id.as_str()), ("refresh_token", self.refresh_token.as_str()), ("grant_type", "refresh_token")];
        let response = self
            .http
            .post(&self.token_url)
            .form(&form)
            .send()
            .map_err(|err| Error::msg(format!("Google Drive cannot be reached: {err}")))?;
        let status = response.status();
        let text = response.text().unwrap_or_default();
        if status.is_success() {
            let granted: Granted = serde_json::from_str(&text).map_err(|err| Error::msg(format!("Google answered the sign-in oddly: {err}")))?;
            *cached = Some((granted.access_token.clone(), Instant::now() + Duration::from_secs(granted.expires_in)));
            return Ok(granted.access_token);
        }
        match serde_json::from_str::<Refused>(&text) {
            Ok(refused) if ["invalid_grant", "invalid_client", "unauthorized_client"].contains(&refused.error.as_str()) => {
                let reason = if refused.error_description.is_empty() { refused.error } else { refused.error_description };
                Err(Error::SignInNeeded(reason))
            }
            _ => Err(Error::msg(format!("Google Drive cannot be reached: sign-in answered {status}"))),
        }
    }

    /// Drop the cached token, after Drive refused it.
    pub fn forget(&self) {
        *self.cached.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}
