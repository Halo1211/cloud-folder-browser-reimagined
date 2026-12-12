//! Cloud account provider identifiers.
//!
//! The C# `CloudAccountProvider` is a plain enum, so it can hold undefined
//! numeric values (for example when an old settings file is loaded). The Rust
//! port keeps that behaviour with a transparent newtype instead of rejecting
//! unknown values during deserialization.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Identifies the cloud service an account belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CloudAccountProvider(i32);

impl CloudAccountProvider {
    pub const MEGA: Self = Self(0);
    pub const YANDEX_DISK: Self = Self(1);
    pub const WEB_DAV: Self = Self(2);
    pub const DROPBOX: Self = Self(3);
    pub const GOOGLE_DRIVE: Self = Self(4);
    pub const ALL_DEBRID: Self = Self(5);
    pub const REAL_DEBRID: Self = Self(6);
    pub const DEBRID_LINK: Self = Self(7);
    pub const PREMIUMIZE: Self = Self(8);
    pub const TOR_BOX: Self = Self(9);

    /// Every provider known to the application, in the C# enum order.
    pub const ALL: [Self; 10] = [
        Self::MEGA,
        Self::YANDEX_DISK,
        Self::WEB_DAV,
        Self::DROPBOX,
        Self::GOOGLE_DRIVE,
        Self::ALL_DEBRID,
        Self::REAL_DEBRID,
        Self::DEBRID_LINK,
        Self::PREMIUMIZE,
        Self::TOR_BOX,
    ];

    /// Wraps a raw numeric value, including values that are not known.
    #[must_use]
    pub const fn from_raw(value: i32) -> Self {
        Self(value)
    }

    /// Returns the numeric value stored on disk and in backups.
    #[must_use]
    pub const fn raw(self) -> i32 {
        self.0
    }

    /// Returns `true` when the value maps to a defined provider.
    #[must_use]
    pub fn is_known(self) -> bool {
        Self::ALL.contains(&self)
    }

    /// Human readable provider name (the C# `ProviderName` property).
    #[must_use]
    pub fn provider_name(self) -> String {
        match self {
            Self::MEGA => "MEGA".to_owned(),
            Self::YANDEX_DISK => "Yandex Disk".to_owned(),
            Self::WEB_DAV => "WebDAV / Nextcloud".to_owned(),
            Self::DROPBOX => "Dropbox".to_owned(),
            Self::GOOGLE_DRIVE => "Google Drive".to_owned(),
            Self::ALL_DEBRID => "AllDebrid".to_owned(),
            Self::REAL_DEBRID => "Real-Debrid".to_owned(),
            Self::DEBRID_LINK => "Debrid-Link".to_owned(),
            Self::PREMIUMIZE => "Premiumize.me".to_owned(),
            Self::TOR_BOX => "TorBox".to_owned(),
            _ => self.0.to_string(),
        }
    }
}

impl Default for CloudAccountProvider {
    fn default() -> Self {
        Self::MEGA
    }
}

impl fmt::Debug for CloudAccountProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_known() {
            f.write_str(&self.provider_name())
        } else {
            write!(f, "CloudAccountProvider({})", self.0)
        }
    }
}

impl fmt::Display for CloudAccountProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.provider_name())
    }
}
