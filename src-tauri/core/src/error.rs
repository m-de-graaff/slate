use serde::{Serialize, Serializer};

use crate::session::SessionError;
use crate::vault::VaultError;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("no session is open")]
    Locked,
    #[error("wrong passcode")]
    WrongPasscode,
    #[error("passcode already in use")]
    PasscodeInUse,
    #[error("passcode too short")]
    PasscodeTooShort,
    #[error("invalid profile name")]
    InvalidName,
    #[error("not available in an ephemeral session")]
    Ephemeral,
    #[error("hotkey could not be registered")]
    BadHotkey,
    #[error("too many tabs")]
    TooManyTabs,
    #[error("invalid address")]
    InvalidAddress,
    #[error("no such tab")]
    NoSuchTab,
    #[error("filter lists could not be updated")]
    UpdateFailed,
    #[error("updates are off")]
    UpdatesOff,
    #[error("updates could not be reached")]
    UpdateUnreachable,
    #[error("the update could not be installed")]
    UpdateNotInstalled,
    #[error("not an extension package")]
    BadExtension,
    #[error("the extension is made for a newer version")]
    ExtensionNewer,
    #[error("the extension needs another one")]
    ExtensionMissing,
    #[error("another extension needs it")]
    ExtensionNeeded,
    #[error("the extension is not installed")]
    NoSuchExtension,
    #[error("the extension is not allowed to")]
    NotAllowed,
    #[error("the extension's storage is full")]
    StorageFull,
    #[error("internal error: {0}")]
    Internal(String),
}

impl AppError {
    /// The only thing the UI ever sees. Internal detail stays in the backend.
    pub fn code(&self) -> &'static str {
        match self {
            AppError::Locked => "locked",
            AppError::WrongPasscode => "wrong_passcode",
            AppError::PasscodeInUse => "passcode_in_use",
            AppError::PasscodeTooShort => "passcode_too_short",
            AppError::InvalidName => "invalid_name",
            AppError::Ephemeral => "ephemeral",
            AppError::BadHotkey => "bad_hotkey",
            AppError::TooManyTabs => "too_many_tabs",
            AppError::InvalidAddress => "invalid_address",
            AppError::NoSuchTab => "no_such_tab",
            AppError::UpdateFailed => "update_failed",
            AppError::UpdatesOff => "updates_off",
            AppError::UpdateUnreachable => "update_unreachable",
            AppError::UpdateNotInstalled => "update_not_installed",
            AppError::BadExtension => "bad_extension",
            AppError::ExtensionNewer => "extension_newer",
            AppError::ExtensionMissing => "extension_missing",
            AppError::ExtensionNeeded => "extension_needed",
            AppError::NoSuchExtension => "no_such_extension",
            AppError::NotAllowed => "not_allowed",
            AppError::StorageFull => "storage_full",
            AppError::Internal(_) => "internal",
        }
    }
}

impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

impl From<VaultError> for AppError {
    fn from(e: VaultError) -> Self {
        match e {
            VaultError::WrongPasscode => AppError::WrongPasscode,
            VaultError::PasscodeInUse => AppError::PasscodeInUse,
            VaultError::PasscodeTooShort => AppError::PasscodeTooShort,
            VaultError::Io(e) => AppError::Internal(e.to_string()),
            VaultError::Crypto(e) => AppError::Internal(e.to_string()),
        }
    }
}

impl From<SessionError> for AppError {
    fn from(e: SessionError) -> Self {
        match e {
            SessionError::InvalidName => AppError::InvalidName,
            SessionError::Db(e) => AppError::Internal(e.to_string()),
            SessionError::Io(e) => AppError::Internal(e.to_string()),
        }
    }
}

impl From<crate::extensions::ExtError> for AppError {
    fn from(e: crate::extensions::ExtError) -> Self {
        use crate::extensions::ExtError;
        match e {
            ExtError::NotAPackage | ExtError::TooLarge | ExtError::BadManifest(_) => AppError::BadExtension,
            ExtError::Newer => AppError::ExtensionNewer,
            ExtError::Missing(_) => AppError::ExtensionMissing,
            ExtError::Needed(_) => AppError::ExtensionNeeded,
            ExtError::NotInstalled => AppError::NoSuchExtension,
            ExtError::NotAllowed(_) => AppError::NotAllowed,
            ExtError::Full => AppError::StorageFull,
            ExtError::Db(e) => AppError::Internal(e.to_string()),
        }
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(e: rusqlite::Error) -> Self {
        AppError::Internal(e.to_string())
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        AppError::Internal(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SessionError;
    use crate::vault::VaultError;

    #[test]
    fn errors_serialise_to_their_code() {
        assert_eq!(serde_json::to_string(&AppError::Locked).unwrap(), "\"locked\"");
        assert_eq!(
            serde_json::to_string(&AppError::Internal("disk detail".into())).unwrap(),
            "\"internal\""
        );
        assert_eq!(AppError::UpdateFailed.code(), "update_failed");
    }

    #[test]
    fn vault_and_session_errors_map_to_codes() {
        assert_eq!(AppError::from(VaultError::WrongPasscode).code(), "wrong_passcode");
        assert_eq!(AppError::from(VaultError::PasscodeInUse).code(), "passcode_in_use");
        assert_eq!(AppError::from(VaultError::PasscodeTooShort).code(), "passcode_too_short");
        assert_eq!(AppError::from(SessionError::InvalidName).code(), "invalid_name");
        assert_eq!(AppError::Ephemeral.code(), "ephemeral");
        assert_eq!(AppError::BadHotkey.code(), "bad_hotkey");
        assert_eq!(AppError::TooManyTabs.code(), "too_many_tabs");
        assert_eq!(AppError::InvalidAddress.code(), "invalid_address");
        assert_eq!(AppError::NoSuchTab.code(), "no_such_tab");
    }
}
