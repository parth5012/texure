use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// The 28 frozen error codes from docs/bridge-contract.md §Error shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    NoConfig,
    Offline,
    AuthFailed,
    Busy,
    NodeOutdated,
    NodeNotClickable,
    NodeNotEditable,
    NodeNotFound,
    InjectFailed,
    CaptureFailed,
    AppNotForeground,
    ScreenOff,
    DeviceLocked,
    HumanSteering,
    RecordingIdle,
    BridgeStopped,
    PortInUse,
    DbNotFound,
    SqlError,
    SnapshotNotFound,
    SnapshotError,
    RestoreError,
    CommitFailed,
    CrossPackageForbidden,
    ActivityNotFound,
    NotificationsDisabled,
    LanPermissionDenied,
    AppCrashed,
}

impl ErrorCode {
    /// All 28 frozen error codes in specification order.
    pub const ALL: [ErrorCode; 28] = [
        ErrorCode::NoConfig,
        ErrorCode::Offline,
        ErrorCode::AuthFailed,
        ErrorCode::Busy,
        ErrorCode::NodeOutdated,
        ErrorCode::NodeNotClickable,
        ErrorCode::NodeNotEditable,
        ErrorCode::NodeNotFound,
        ErrorCode::InjectFailed,
        ErrorCode::CaptureFailed,
        ErrorCode::AppNotForeground,
        ErrorCode::ScreenOff,
        ErrorCode::DeviceLocked,
        ErrorCode::HumanSteering,
        ErrorCode::RecordingIdle,
        ErrorCode::BridgeStopped,
        ErrorCode::PortInUse,
        ErrorCode::DbNotFound,
        ErrorCode::SqlError,
        ErrorCode::SnapshotNotFound,
        ErrorCode::SnapshotError,
        ErrorCode::RestoreError,
        ErrorCode::CommitFailed,
        ErrorCode::CrossPackageForbidden,
        ErrorCode::ActivityNotFound,
        ErrorCode::NotificationsDisabled,
        ErrorCode::LanPermissionDenied,
        ErrorCode::AppCrashed,
    ];

    /// String identifier for the error code (uppercase snake case).
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::NoConfig => "NO_CONFIG",
            Self::Offline => "OFFLINE",
            Self::AuthFailed => "AUTH_FAILED",
            Self::Busy => "BUSY",
            Self::NodeOutdated => "NODE_OUTDATED",
            Self::NodeNotClickable => "NODE_NOT_CLICKABLE",
            Self::NodeNotEditable => "NODE_NOT_EDITABLE",
            Self::NodeNotFound => "NODE_NOT_FOUND",
            Self::InjectFailed => "INJECT_FAILED",
            Self::CaptureFailed => "CAPTURE_FAILED",
            Self::AppNotForeground => "APP_NOT_FOREGROUND",
            Self::ScreenOff => "SCREEN_OFF",
            Self::DeviceLocked => "DEVICE_LOCKED",
            Self::HumanSteering => "HUMAN_STEERING",
            Self::RecordingIdle => "RECORDING_IDLE",
            Self::BridgeStopped => "BRIDGE_STOPPED",
            Self::PortInUse => "PORT_IN_USE",
            Self::DbNotFound => "DB_NOT_FOUND",
            Self::SqlError => "SQL_ERROR",
            Self::SnapshotNotFound => "SNAPSHOT_NOT_FOUND",
            Self::SnapshotError => "SNAPSHOT_ERROR",
            Self::RestoreError => "RESTORE_ERROR",
            Self::CommitFailed => "COMMIT_FAILED",
            Self::CrossPackageForbidden => "CROSS_PACKAGE_FORBIDDEN",
            Self::ActivityNotFound => "ACTIVITY_NOT_FOUND",
            Self::NotificationsDisabled => "NOTIFICATIONS_DISABLED",
            Self::LanPermissionDenied => "LAN_PERMISSION_DENIED",
            Self::AppCrashed => "APP_CRASHED",
        }
    }

    /// Official agent remediation hint per docs/bridge-contract.md §Error shape.
    pub const fn agent_hint(&self) -> &'static str {
        match self {
            Self::NoConfig => "create ~/.config/texure/config.toml or set TEXURE_URL/TEXURE_TOKEN",
            Self::Offline => "same LAN? app open? fg service alive?",
            Self::AuthFailed => "re-paste fresh token from overlay",
            Self::Busy => "wait for owner release / ask owner",
            Self::NodeOutdated => "re-run device_tree, re-target",
            Self::NodeNotClickable => "pick a clickable node from the latest tree",
            Self::NodeNotEditable => "tap the editable field first, then type",
            Self::NodeNotFound => "ids only come from the latest device_tree",
            Self::InjectFailed => "re-fetch tree, retry once; bundle evidence",
            Self::CaptureFailed => "foreground the app; device_tree still works",
            Self::AppNotForeground => "bring app forward explicitly (no auto-launch)",
            Self::ScreenOff => "wake + reopen app (human step)",
            Self::DeviceLocked => "unlock device first",
            Self::HumanSteering => "re-plan signal: device_tree then continue",
            Self::RecordingIdle => "start with POST /recording/start first",
            Self::BridgeStopped => "restart service via overlay, reconnect",
            Self::PortInUse => "free the occupier; service stays stopped",
            Self::DbNotFound => "verify database name via GET /state/db/tables",
            Self::SqlError => "verify SQL statement syntax and parameters",
            Self::SnapshotNotFound => "verify snapshot name via GET /state/snapshots",
            Self::SnapshotError => "verify storage space and permissions",
            Self::RestoreError => "verify snapshot integrity",
            Self::CommitFailed => "retry mutation",
            Self::CrossPackageForbidden => "intents must target own package (Guardrail G6)",
            Self::ActivityNotFound => "verify activity filter or URI scheme",
            Self::NotificationsDisabled => "grant POST_NOTIFICATIONS runtime permission",
            Self::LanPermissionDenied => "grant ACCESS_LOCAL_NETWORK (Android 17+) or NEARBY_WIFI_DEVICES (Android 13-16) in Settings, or use companion tunnel",
            Self::AppCrashed => "read the crash bundle (stack, last tree, logcat), fix the cause, relaunch the app",
        }
    }

    /// Default human-readable error message.
    pub const fn default_message(&self) -> &'static str {
        match self {
            Self::NoConfig => "no config file or env vars",
            Self::Offline => "device unreachable",
            Self::AuthFailed => "token mismatch",
            Self::Busy => "second client during single-flight",
            Self::NodeOutdated => "tree refreshed since reference; re-run /ui-tree",
            Self::NodeNotClickable => "tap onto non-clickable node",
            Self::NodeNotEditable => "type into non-editable node",
            Self::NodeNotFound => "node id not found",
            Self::InjectFailed => "injection methods failed",
            Self::CaptureFailed => "screenshot capture failed",
            Self::AppNotForeground => "mutation while backgrounded",
            Self::ScreenOff => "display off",
            Self::DeviceLocked => "keyguard locked",
            Self::HumanSteering => "human touch detected mid-action",
            Self::RecordingIdle => "/recording/stop with no active session",
            Self::BridgeStopped => "bridge service was stopped mid-action",
            Self::PortInUse => "fixed port occupied on device",
            Self::DbNotFound => "target database does not exist",
            Self::SqlError => "SQL syntax or execution error",
            Self::SnapshotNotFound => "snapshot archive does not exist",
            Self::SnapshotError => "snapshot creation failure",
            Self::RestoreError => "snapshot restoration failure",
            Self::CommitFailed => "preference commit failure",
            Self::CrossPackageForbidden => "target package is foreign / cross-package",
            Self::ActivityNotFound => "intent could not resolve to any activity in target package",
            Self::NotificationsDisabled => "app notification permission denied or disabled",
            Self::LanPermissionDenied => {
                "local network permission denied (ACCESS_LOCAL_NETWORK / NEARBY_WIFI_DEVICES)"
            }
            Self::AppCrashed => "app crashed or ANR'd during the last action",
        }
    }

    /// Format single-line error text for the standard MCP tool response:
    /// `CODE: message; hint` (guardrail: one-line `CODE: message` + hint always).
    /// Line breaks are collapsed so a multi-line bridge body stays one line.
    pub fn formatted_single_line(&self, custom_msg: Option<&str>) -> String {
        let msg = custom_msg.unwrap_or_else(|| self.default_message());
        let flat: String = msg
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .collect();
        format!("{}: {}; {}", self.as_str(), flat, self.agent_hint())
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl std::error::Error for ErrorCode {}

impl FromStr for ErrorCode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        Self::ALL
            .iter()
            .copied()
            .find(|code| code.as_str() == trimmed)
            .ok_or_else(|| format!("Unknown error code: {trimmed}"))
    }
}

/// Standard bridge error body contained within error envelopes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
}

impl BridgeError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        let hint = Some(code.agent_hint().to_string());
        Self {
            code,
            message: message.into(),
            hint,
            owner: None,
        }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn with_owner(mut self, owner: impl Into<String>) -> Self {
        self.owner = Some(owner.into());
        self
    }
}

impl fmt::Display for BridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for BridgeError {}

/// HTTP/JSON error envelope `{ "error": { "code": "...", "message": "..." } }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeErrorEnvelope {
    pub error: BridgeError,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ws_connected: Option<bool>,
}

impl BridgeErrorEnvelope {
    pub fn from_error(error: BridgeError) -> Self {
        Self {
            error,
            http_status: None,
            bridge_url: None,
            ws_connected: None,
        }
    }

    pub fn from_code(code: ErrorCode) -> Self {
        Self::from_error(BridgeError::new(code, code.default_message()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::path::Path;

    #[test]
    fn test_all_28_error_codes_roundtrip() {
        assert_eq!(ErrorCode::ALL.len(), 28);
        let mut seen = HashSet::new();
        for code in &ErrorCode::ALL {
            assert!(seen.insert(code.as_str()), "duplicate code: {code}");
            let json = serde_json::to_string(code).expect("serialize error code");
            let expected_json = format!("\"{}\"", code.as_str());
            assert_eq!(json, expected_json);

            let parsed: ErrorCode = serde_json::from_str(&json).expect("deserialize error code");
            assert_eq!(parsed, *code);

            let from_str_res = ErrorCode::from_str(code.as_str()).expect("from_str");
            assert_eq!(from_str_res, *code);

            assert!(!code.agent_hint().is_empty());
            assert!(!code.default_message().is_empty());
        }
        assert!(ErrorCode::from_str("UNKNOWN_ERROR_CODE").is_err());
    }

    #[test]
    fn test_bridge_error_envelope_serialization() {
        let envelope = BridgeErrorEnvelope::from_code(ErrorCode::NodeOutdated);
        let val = serde_json::to_value(&envelope).expect("to_value");
        assert_eq!(val["error"]["code"], "NODE_OUTDATED");
        assert_eq!(
            val["error"]["message"],
            "tree refreshed since reference; re-run /ui-tree"
        );
    }

    #[test]
    fn test_all_27_error_fixtures_deserialize() {
        let fixtures_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contract/fixtures");
        let mut fixture_paths: Vec<_> = std::fs::read_dir(&fixtures_dir)
            .expect("read contract/fixtures")
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                let name = path.file_name()?.to_str()?;
                if name.starts_with("error_") && name.ends_with(".json") {
                    Some(path)
                } else {
                    None
                }
            })
            .collect();
        fixture_paths.sort();

        assert_eq!(
            fixture_paths.len(),
            27,
            "expected 27 error_*.json fixtures, found {}",
            fixture_paths.len()
        );

        let mut seen_codes = HashSet::new();
        for path in &fixture_paths {
            let content = std::fs::read_to_string(path)
                .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
            let envelope: BridgeErrorEnvelope = serde_json::from_str(&content)
                .unwrap_or_else(|e| panic!("failed to parse {}: {e}", path.display()));

            let expected_filename =
                format!("error_{}.json", envelope.error.code.as_str().to_lowercase());
            let actual_filename = path.file_name().unwrap().to_str().unwrap();
            assert_eq!(
                actual_filename, expected_filename,
                "fixture filename mismatch for {}",
                envelope.error.code
            );

            assert!(
                !envelope.error.message.trim().is_empty(),
                "empty message in {}",
                path.display()
            );
            if let Some(h) = envelope.error.hint.as_deref() {
                assert_eq!(
                    h,
                    envelope.error.code.agent_hint(),
                    "hint mismatch in {}",
                    path.display()
                );
            }
            if matches!(
                envelope.error.code,
                ErrorCode::NodeNotClickable
                    | ErrorCode::NodeNotEditable
                    | ErrorCode::NodeNotFound
                    | ErrorCode::InjectFailed
                    | ErrorCode::CaptureFailed
                    | ErrorCode::AppNotForeground
                    | ErrorCode::ScreenOff
                    | ErrorCode::DeviceLocked
                    | ErrorCode::HumanSteering
                    | ErrorCode::RecordingIdle
                    | ErrorCode::BridgeStopped
            ) {
                assert!(
                    envelope.error.hint.is_some(),
                    "expected BridgeModels enum-backed fixture {} to carry hint",
                    path.display()
                );
            }
            if !matches!(
                envelope.error.code,
                ErrorCode::NoConfig
                    | ErrorCode::Offline
                    | ErrorCode::AuthFailed
                    | ErrorCode::Busy
                    | ErrorCode::NodeOutdated
            ) {
                assert!(
                    !envelope
                        .error
                        .message
                        .contains(envelope.error.code.agent_hint()),
                    "fixture {} glued hint into message",
                    path.display()
                );
            }
            seen_codes.insert(envelope.error.code);
        }

        // All 28 error codes except device-only PORT_IN_USE have a fixture.
        assert_eq!(seen_codes.len(), 27);
        assert!(!seen_codes.contains(&ErrorCode::PortInUse));
    }
}
