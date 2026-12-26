//! Extension seam for Phase 5 (AI Copilot, Microsoft Entra ID, CLI/MCP).
//! Core modules implement these traits; extensions only consume them.

use crate::ldap::SessionPool;
use crate::models::{LdapAttribute, PageResult, ServerInfo};
use crate::schema::ResolvedClassSchema;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// Read-only view of live directory sessions exposed to extensions (AI, CLI, MCP).
#[async_trait]
pub trait DirectoryContext: Send + Sync {
    fn server_info(&self, conn_id: &str) -> Option<ServerInfo>;
    fn resolved_schema(
        &self,
        conn_id: &str,
        object_classes: &[String],
    ) -> Option<ResolvedClassSchema>;
    async fn sample_attributes(
        &self,
        conn_id: &str,
        dn: &str,
    ) -> Result<Vec<LdapAttribute>, String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackendKind {
    Ldap,
    EntraGraph,
}

/// Browsing abstraction shared by the LDAP backend (now) and the Entra Graph backend (Phase 5).
/// Entra maps `@odata.nextLink` to `PageResult::next_cookie`.
#[async_trait]
pub trait DirectoryBackend: Send + Sync {
    fn kind(&self) -> BackendKind;
    async fn list_children(
        &self,
        conn_id: &str,
        parent_id: &str,
        cursor: Option<String>,
    ) -> Result<PageResult, String>;
    async fn read_entry(
        &self,
        conn_id: &str,
        id: &str,
        include_operational: bool,
    ) -> Result<Vec<LdapAttribute>, String>;
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderConfig {
    /// e.g. "https://api.openai.com/v1" or "http://localhost:11434/v1"
    pub endpoint_url: String,
    /// e.g. "gpt-4o-mini" or "qwen2.5-coder:7b"
    pub model: String,
    pub enabled: bool,
}

/// Pluggable AI extension, implemented in Phase 5 without altering core LDAP modules.
#[async_trait]
pub trait CopilotExtension: Send + Sync {
    async fn natural_language_to_filter(
        &self,
        conn_id: &str,
        prompt: &str,
        ctx: &dyn DirectoryContext,
    ) -> Result<String, String>;

    async fn summarize_ldif_risk(&self, ldif_diff: &str) -> Result<String, String>;
}

#[async_trait]
impl DirectoryContext for SessionPool {
    fn server_info(&self, conn_id: &str) -> Option<ServerInfo> {
        self.get_session(conn_id).ok().map(|s| (*s.server).clone())
    }

    fn resolved_schema(
        &self,
        conn_id: &str,
        object_classes: &[String],
    ) -> Option<ResolvedClassSchema> {
        self.schema(conn_id)
            .ok()
            .map(|schema| schema.resolve_effective_attributes(object_classes))
    }

    async fn sample_attributes(
        &self,
        conn_id: &str,
        dn: &str,
    ) -> Result<Vec<LdapAttribute>, String> {
        self.get_entry(conn_id, dn, false)
            .await
            .map_err(|e| e.to_string())
    }
}

#[async_trait]
impl DirectoryBackend for SessionPool {
    fn kind(&self) -> BackendKind {
        BackendKind::Ldap
    }

    async fn list_children(
        &self,
        conn_id: &str,
        parent_id: &str,
        cursor: Option<String>,
    ) -> Result<PageResult, String> {
        self.fetch_children(conn_id, parent_id, cursor)
            .await
            .map_err(|e| e.to_string())
    }

    async fn read_entry(
        &self,
        conn_id: &str,
        id: &str,
        include_operational: bool,
    ) -> Result<Vec<LdapAttribute>, String> {
        self.get_entry(conn_id, id, include_operational)
            .await
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_object_safe(
        _ctx: &dyn DirectoryContext,
        _backend: &dyn DirectoryBackend,
        _copilot: Option<&dyn CopilotExtension>,
    ) {
    }

    #[test]
    fn session_pool_implements_extension_traits() {
        let pool = SessionPool::new();
        assert_object_safe(&pool, &pool, None);
        assert_eq!(DirectoryBackend::kind(&pool), BackendKind::Ldap);
        assert!(DirectoryContext::server_info(&pool, "missing").is_none());
        assert!(DirectoryContext::resolved_schema(&pool, "missing", &[]).is_none());
    }
}
