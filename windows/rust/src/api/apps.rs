//! Installed phone apps and their icons.

use super::types::BridgeError;
use crate::core::{self, on_runtime};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneApp {
    pub package: String,
    pub label: String,
    pub version_name: String,
    pub is_system: bool,
    pub last_update_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppIcon {
    pub package: String,
    pub png: Vec<u8>,
}

pub async fn list_apps(include_system: bool) -> Result<Vec<PhoneApp>, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.list_apps(include_system).await }).await.map(|v| {
        v.into_iter()
            .map(|a| PhoneApp {
                package: a.package,
                label: a.label,
                version_name: a.version_name,
                is_system: a.is_system,
                last_update_ms: a.last_update_ms,
            })
            .collect()
    })
}

pub async fn fetch_app_icons(packages: Vec<String>) -> Result<Vec<AppIcon>, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.fetch_app_icons(packages).await })
        .await
        .map(|v| v.into_iter().map(|i| AppIcon { package: i.package, png: i.png_bytes }).collect())
}
