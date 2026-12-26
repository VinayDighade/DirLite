use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SecurityMode {
    Plain,
    StartTls,
    Ldaps,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionProfile {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub security: SecurityMode,
    pub trust_self_signed: bool,
    pub custom_ca_pem: Option<String>,
    pub bind_dn: Option<String>,
    pub base_dn: Option<String>,
    pub page_size: i32,
    pub read_only: bool,
}

/// Result of RootDSE discovery performed on every (re)connect.
#[derive(Debug, Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    /// Browse roots: the profile's custom Base DN, or every advertised naming context.
    pub roots: Vec<String>,
    pub naming_contexts: Vec<String>,
    pub subschema_dn: Option<String>,
    pub vendor_name: Option<String>,
    pub vendor_version: Option<String>,
    pub is_active_directory: bool,
    pub supports_paged_results: bool,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TreeNode {
    pub dn: String,
    pub rdn: String,
    pub object_classes: Vec<String>,
    pub has_children: bool,
    pub is_referral: bool,
    pub icon_type: String,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PageResult {
    pub nodes: Vec<TreeNode>,
    pub next_cookie: Option<String>,
    pub has_more: bool,
    /// The server ignored paging and stopped at its size limit (rc=4); `nodes` is partial.
    pub size_limit_exceeded: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(tag = "kind", content = "data", rename_all = "camelCase")]
pub enum RawValue {
    Text(String),
    Binary(Vec<u8>),
}

impl RawValue {
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            RawValue::Text(text) => text.as_bytes(),
            RawValue::Binary(bytes) => bytes,
        }
    }
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AttributeValue {
    pub raw: RawValue,
    pub display_text: String,
    pub decoded_hint: Option<String>,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LdapAttribute {
    pub name: String,
    pub values: Vec<AttributeValue>,
    pub is_operational: bool,
    pub is_binary: bool,
    pub is_readonly: bool,
    pub must_contain: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AttrModOp {
    Add,
    Delete,
    Replace,
}

/// One attribute modification sent from the UI or produced by the LDIF parser.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AttrMod {
    pub op: AttrModOp,
    pub name: String,
    #[serde(default)]
    pub values: Vec<RawValue>,
}

/// Attribute with raw values, used for LDIF rendering, entry creation and snapshots.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LdifAttr {
    pub name: String,
    pub values: Vec<RawValue>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SearchScope {
    Base,
    OneLevel,
    Subtree,
}

fn default_max_results() -> usize {
    10_000
}

#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SearchRequest {
    pub base_dn: String,
    pub scope: SearchScope,
    pub filter: String,
    #[serde(default)]
    pub attributes: Vec<String>,
    #[serde(default = "default_max_results")]
    pub max_results: usize,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub dn: String,
    pub attributes: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct SearchSummary {
    pub count: usize,
    pub truncated: bool,
    pub cancelled: bool,
    pub elapsed_ms: u64,
}

#[derive(Debug, Serialize, Clone)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SearchEvent {
    Batch { hits: Vec<SearchHit> },
    Done { summary: SearchSummary },
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SavedSearch {
    pub id: String,
    pub connection_id: String,
    pub name: String,
    pub base_dn: String,
    pub scope: SearchScope,
    pub filter: String,
    pub attributes: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ChangeKind {
    Add,
    Delete,
    Modify,
    ModDn,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PlannedChange {
    pub index: usize,
    pub dn: String,
    pub kind: ChangeKind,
    pub change_ldif: String,
    pub before_ldif: Option<String>,
    pub after_ldif: Option<String>,
    pub conflict: Option<String>,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ImportPlanView {
    pub plan_id: String,
    pub file_name: String,
    pub records: Vec<PlannedChange>,
    pub conflict_count: usize,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ApplyFailure {
    pub index: usize,
    pub dn: String,
    pub message: String,
}

#[derive(Debug, Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct ApplyReport {
    pub applied: usize,
    pub skipped: usize,
    pub failed: Option<ApplyFailure>,
    pub audit_ids: Vec<i64>,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ExportSummary {
    pub path: String,
    pub count: usize,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DnParts {
    pub rdn_attr: String,
    pub rdn_value: String,
    pub parent_dn: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_value_wire_format_is_stable() {
        let text = serde_json::to_string(&RawValue::Text("a".into())).unwrap();
        assert_eq!(text, r#"{"kind":"text","data":"a"}"#);
        let bin = serde_json::to_string(&RawValue::Binary(vec![1, 2])).unwrap();
        assert_eq!(bin, r#"{"kind":"binary","data":[1,2]}"#);
        let back: RawValue = serde_json::from_str(r#"{"kind":"binary","data":[255]}"#).unwrap();
        assert_eq!(back, RawValue::Binary(vec![255]));
    }

    #[test]
    fn enums_and_events_use_camel_case() {
        assert_eq!(
            serde_json::to_string(&SecurityMode::StartTls).unwrap(),
            r#""startTls""#
        );
        assert_eq!(
            serde_json::to_string(&ChangeKind::ModDn).unwrap(),
            r#""modDn""#
        );
        let done = SearchEvent::Done {
            summary: SearchSummary::default(),
        };
        assert_eq!(
            serde_json::to_string(&done).unwrap(),
            r#"{"type":"done","summary":{"count":0,"truncated":false,"cancelled":false,"elapsedMs":0}}"#
        );
    }

    #[test]
    fn attr_mod_values_default_to_empty() {
        let m: AttrMod = serde_json::from_str(r#"{"op":"delete","name":"mail"}"#).unwrap();
        assert_eq!(m.op, AttrModOp::Delete);
        assert!(m.values.is_empty());
    }

    #[test]
    fn search_request_defaults() {
        let r: SearchRequest =
            serde_json::from_str(r#"{"baseDn":"dc=x","scope":"subtree","filter":"(cn=*)"}"#)
                .unwrap();
        assert_eq!(r.max_results, 10_000);
        assert!(r.attributes.is_empty());
        assert_eq!(r.scope, SearchScope::Subtree);
    }
}
