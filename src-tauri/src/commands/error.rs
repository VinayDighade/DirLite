use crate::ldap::DirError;
use crate::storage::StorageError;
use ldap3::LdapError;
use serde::Serialize;

/// Error shape returned to the webview by every failed command. Never contains secrets (G3.8).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CmdError {
    /// Stable machine-readable category used by the UI.
    pub kind: &'static str,
    pub message: String,
    /// LDAP result code when available (e.g. 49 invalidCredentials, 32 noSuchObject).
    pub code: Option<u32>,
}

pub type CmdResult<T> = Result<T, CmdError>;

impl CmdError {
    pub fn new(kind: &'static str, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            code: None,
        }
    }
}

fn ldap_result_message(rc: u32, text: &str) -> String {
    let what = match rc {
        3 => "Time limit exceeded",
        4 => "Size limit exceeded",
        8 => "Stronger authentication required (use StartTLS or LDAPS)",
        10 => "Referral",
        11 => "Administrative limit exceeded",
        16 => "No such attribute or value",
        17 => "Undefined attribute type",
        19 => "Constraint violation",
        20 => "Attribute or value already exists",
        21 => "Invalid attribute syntax",
        32 => "No such object",
        34 => "Invalid DN syntax",
        49 => "Invalid credentials",
        50 => "Insufficient access rights",
        51 => "Server busy",
        52 => "Server unavailable",
        53 => "Server unwilling to perform",
        64 => "Naming violation",
        65 => "Object class violation",
        66 => "Not allowed on non-leaf entry",
        67 => "Not allowed on RDN",
        68 => "Entry already exists",
        69 => "Object class modifications prohibited",
        80 => "Other server error",
        _ => "LDAP operation failed",
    };
    let text = text.trim();
    if text.is_empty() {
        format!("{what} ({rc})")
    } else {
        format!("{what} ({rc}): {text}")
    }
}

impl From<DirError> for CmdError {
    fn from(err: DirError) -> Self {
        let code = err.ldap_code();
        let kind = match &err {
            DirError::Ldap(LdapError::Timeout { .. }) | DirError::Timeout => "timeout",
            DirError::Ldap(LdapError::FilterParsing) => "invalidFilter",
            DirError::Ldap(_) => "ldap",
            DirError::Tls(_) => "tls",
            DirError::ReadOnlyViolation(_) => "readOnly",
            DirError::ProtectedAttribute(_) => "protectedAttribute",
            DirError::NotConnected(_) => "notConnected",
            DirError::InvalidCookie | DirError::InvalidInput(_) => "invalidInput",
            DirError::WriteOutcomeUnknown => "writeOutcomeUnknown",
            DirError::PartialFailure { .. } => "partialFailure",
        };
        let message = match &err {
            DirError::Ldap(LdapError::LdapResult { result }) => {
                ldap_result_message(result.rc, &result.text)
            }
            DirError::Ldap(LdapError::FilterParsing) => "Invalid LDAP filter syntax".to_string(),
            DirError::Ldap(LdapError::Timeout { .. }) | DirError::Timeout => {
                "The directory server did not respond in time".to_string()
            }
            other => other.to_string(),
        };
        Self {
            kind,
            message,
            code,
        }
    }
}

impl From<StorageError> for CmdError {
    fn from(err: StorageError) -> Self {
        Self::new("storage", err.to_string())
    }
}

impl From<std::io::Error> for CmdError {
    fn from(err: std::io::Error) -> Self {
        Self::new("io", err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_read_only_and_messages() {
        let e: CmdError = DirError::ReadOnlyViolation("Prod AD".into()).into();
        assert_eq!(e.kind, "readOnly");
        assert!(e.message.contains("Prod AD"));
        assert_eq!(e.code, None);
        let f: CmdError = DirError::Ldap(LdapError::FilterParsing).into();
        assert_eq!(f.kind, "invalidFilter");
        assert_eq!(
            ldap_result_message(49, " data 52e "),
            "Invalid credentials (49): data 52e"
        );
        assert_eq!(ldap_result_message(32, ""), "No such object (32)");
    }

    #[test]
    fn serializes_camel_case() {
        let json = serde_json::to_string(&CmdError::new("ldap", "x")).unwrap();
        assert_eq!(json, r#"{"kind":"ldap","message":"x","code":null}"#);
    }

    #[test]
    fn maps_write_outcome_unknown_and_audit_after_write() {
        let unknown: CmdError = DirError::WriteOutcomeUnknown.into();
        assert_eq!(unknown.kind, "writeOutcomeUnknown");

        let audit: CmdError = crate::mutate::ChangeError::AuditAfterWrite(StorageError::Db(
            rusqlite::Error::InvalidQuery,
        ))
        .into();
        assert_eq!(audit.kind, "storage");
        assert!(audit.message.contains("directory change succeeded"));
    }
}
