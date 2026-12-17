use crate::tools::KeyPressKey;
use crate::tree::UiTree;
use serde::{Deserialize, Serialize};

/// Request body for `POST /tap`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TapRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<u64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u64>,

    /// Optional semantic node hash (map #36, #29): when present the bridge
    /// prefers the given index on hash match, else resolves by hash across
    /// the fresh tree, else refuses with `NODE_OUTDATED`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,

    pub rev: u64,
}

impl TapRequest {
    pub fn new(rev: u64) -> Self {
        Self {
            node: None,
            index: None,
            hash: None,
            rev,
        }
    }

    pub fn with_node(mut self, node: u64) -> Self {
        self.node = Some(node);
        self
    }

    pub fn with_index(mut self, index: u64) -> Self {
        self.index = Some(index);
        self
    }

    pub fn with_hash(mut self, hash: impl Into<String>) -> Self {
        self.hash = Some(hash.into());
        self
    }
}

/// Request body for `POST /type`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<u64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u64>,

    /// Optional semantic node hash; same verify-at-execute semantics as
    /// `POST /tap` (map #36, #29).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,

    pub text: String,

    pub rev: u64,
}

impl TypeRequest {
    pub fn new(text: impl Into<String>, rev: u64) -> Self {
        Self {
            node: None,
            index: None,
            hash: None,
            text: text.into(),
            rev,
        }
    }

    pub fn with_node(mut self, node: u64) -> Self {
        self.node = Some(node);
        self
    }

    pub fn with_index(mut self, index: u64) -> Self {
        self.index = Some(index);
        self
    }

    pub fn with_hash(mut self, hash: impl Into<String>) -> Self {
        self.hash = Some(hash.into());
        self
    }
}

/// Request body for `POST /keypress`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyPressRequest {
    pub key: KeyPressKey,
}

impl KeyPressRequest {
    pub fn new(key: KeyPressKey) -> Self {
        Self { key }
    }
}

/// Standard success envelope returned by mutation endpoints (`/tap`, `/type`, `/keypress`, `/back`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeSuccessResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<u64>,
}

impl BridgeSuccessResponse {
    pub fn ok() -> Self {
        Self {
            ok: true,
            rev: None,
        }
    }

    pub fn ok_with_rev(rev: u64) -> Self {
        Self {
            ok: true,
            rev: Some(rev),
        }
    }
}

/// Broadcast event pushed over `ws://<host>:<port>/ws`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeChangedEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    pub rev: u64,
}

impl TreeChangedEvent {
    pub const EVENT_TYPE: &'static str = "tree_changed";

    pub fn new(rev: u64) -> Self {
        Self {
            event_type: Self::EVENT_TYPE.to_string(),
            rev,
        }
    }
}

/// Build information metadata in crash bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildInfo {
    pub application_id: String,
    pub version_name: String,
    pub bridge_rev: String,
}

/// Logged action preceding a crash.
///
/// Kept for API compatibility. `CrashBundle::last_actions` is a list of
/// opaque values, because the bridge currently emits plain action strings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastAction {
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<u64>,
    pub rev: u64,
    pub result: String,
}

/// Debug crash/ANR bundle returned by `GET /last-crash`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashBundle {
    pub timestamp: u64,
    /// `exception` | `anr` | `exit_info`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub stack_trace: String,
    /// Absent when the bridge could not capture a tree (e.g. frozen looper).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_tree: Option<UiTree>,
    /// Opaque action records from the bridge (currently strings such as
    /// `"GET /tap"`), kept as values so the shape can grow additively.
    #[serde(default)]
    pub last_actions: Vec<serde_json::Value>,
    pub build_info: BuildInfo,
    /// Main-looper block duration for `kind = anr`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_ms: Option<u64>,
    /// `ApplicationExitInfo` reason for `kind = exit_info`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_reason: Option<i32>,
    /// Last 50 logcat entries (shape of `GET /logs`).
    #[serde(default)]
    pub recent_logcat: Vec<serde_json::Value>,
    /// Last 5 failed HTTP requests (shape of `GET /network/history`).
    #[serde(default)]
    pub failed_requests: Vec<serde_json::Value>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tap_response_fixture_deserialization() {
        let json_str = include_str!("../../../contract/fixtures/tap_response.json");
        let resp: BridgeSuccessResponse =
            serde_json::from_str(json_str).expect("deserialize tap_response");
        assert!(resp.ok);
    }

    #[test]
    fn test_crash_bundle_fixture_deserialization() {
        let bundle: CrashBundle =
            serde_json::from_str(include_str!("../../../contract/fixtures/crash_bundle.json"))
                .expect("deserialize crash_bundle");
        assert_eq!(bundle.kind.as_deref(), Some("anr"));
        assert_eq!(bundle.blocked_ms, Some(4120));
        assert!(bundle.last_tree.is_some());
        assert_eq!(bundle.last_actions.len(), 1);
        assert_eq!(bundle.recent_logcat.len(), 1);
        assert_eq!(bundle.failed_requests.len(), 1);
    }

    #[test]
    fn test_tree_changed_event_serialization() {
        let event = TreeChangedEvent::new(43);
        let val = serde_json::to_value(&event).unwrap();
        assert_eq!(val["type"], "tree_changed");
        assert_eq!(val["rev"], 43);
    }

    #[test]
    fn test_tap_request_hash_optional() {
        let req = TapRequest::new(42)
            .with_node(3)
            .with_hash("9f3ac21b04e5d678");
        let val = serde_json::to_value(&req).unwrap();
        assert_eq!(val["hash"], "9f3ac21b04e5d678");
        let back: TapRequest = serde_json::from_value(val).unwrap();
        assert_eq!(back.hash.as_deref(), Some("9f3ac21b04e5d678"));
        // Legacy payload without hash deserializes to None (additive wire compat).
        let legacy: TapRequest = serde_json::from_str(r#"{"node":0,"rev":7}"#).unwrap();
        assert_eq!(legacy.hash, None);
        // Hash-only targeting (no index) remains a well-formed request.
        let hash_only = TapRequest::new(42).with_hash("aaaaaaaaaaaaaaaa");
        assert!(hash_only.node.is_none() && hash_only.index.is_none());
    }

    #[test]
    fn test_type_request_hash_optional() {
        let req = TypeRequest::new("hello", 42)
            .with_node(5)
            .with_hash("bbbbbbbbbbbbbbbb");
        let val = serde_json::to_value(&req).unwrap();
        assert_eq!(val["hash"], "bbbbbbbbbbbbbbbb");
        let back: TypeRequest = serde_json::from_value(val).unwrap();
        assert_eq!(back.hash.as_deref(), Some("bbbbbbbbbbbbbbbb"));
        let legacy: TypeRequest =
            serde_json::from_str(r#"{"node":5,"text":"hello","rev":7}"#).unwrap();
        assert_eq!(legacy.hash, None);
    }
}
