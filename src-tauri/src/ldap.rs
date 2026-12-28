use crate::ad_codec;
use crate::models::{
    AttrMod, AttrModOp, AttributeValue, ConnectionProfile, LdapAttribute, PageResult, RawValue,
    SecurityMode, ServerInfo, TreeNode,
};
use crate::schema::DirectorySchema;
use arc_swap::ArcSwap;
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use dashmap::DashMap;
use ldap3::controls::{Control, ControlType, PagedResults};
use ldap3::{
    Ldap, LdapConnAsync, LdapConnSettings, LdapError, LdapResult, Mod, ResultEntry, Scope,
    SearchEntry, SearchResult,
};
use native_tls::{Certificate, TlsConnector};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use thiserror::Error;
use tokio::sync::Mutex as AsyncMutex;

/// TCP/TLS connect timeout (G3.2).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Per-operation timeout for every LDAP request.
pub const OP_TIMEOUT: Duration = Duration::from_secs(30);
/// Upper bound for the whole connect + bind + RootDSE + schema sequence.
const CONNECT_BUDGET: Duration = Duration::from_secs(60);
/// Timeout for the liveness probe used to disambiguate operation timeouts.
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// Safety cap for the AD `;range=` loop (10,000 pages x 1,500 values).
const RANGE_LOOP_MAX_PAGES: usize = 10_000;
pub const MIN_PAGE_SIZE: i32 = 50;
pub const MAX_PAGE_SIZE: i32 = 1000;
const OID_PAGED_RESULTS: &str = "1.2.840.113556.1.4.319";
const OID_AD_CAPABILITY: &str = "1.2.840.113556.1.4.800";
/// AD ignores `+`; these constructed attributes must be requested explicitly.
const AD_CONSTRUCTED_ATTRS: &[&str] = &[
    "msDS-User-Account-Control-Computed",
    "msDS-UserPasswordExpiryTimeComputed",
    "canonicalName",
];

#[derive(Debug, Error)]
pub enum DirError {
    #[error("LDAP error: {0}")]
    Ldap(#[from] LdapError),
    #[error("TLS configuration error: {0}")]
    Tls(#[from] native_tls::Error),
    #[error("Connection '{0}' is locked in Read-Only mode")]
    ReadOnlyViolation(String),
    #[error("Attempted to modify protected/operational attribute: {0}")]
    ProtectedAttribute(String),
    #[error("Connection '{0}' not found")]
    NotConnected(String),
    #[error("Invalid paging cookie")]
    InvalidCookie,
    #[error("Operation timed out")]
    Timeout,
    #[error("Invalid input: {0}")]
    InvalidInput(String),
    #[error(
        "Connection lost while a write was in flight; the outcome is unknown. Refresh the entry before retrying."
    )]
    WriteOutcomeUnknown,
    #[error("Deleted {deleted} entries before failing: {message}")]
    PartialFailure { deleted: u64, message: String },
}

impl DirError {
    /// LDAP result code, when the error is a server result (e.g. 32 noSuchObject, 49 invalidCredentials).
    pub fn ldap_code(&self) -> Option<u32> {
        match self {
            DirError::Ldap(LdapError::LdapResult { result }) => Some(result.rc),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub struct LdapSession {
    pub profile: Arc<ConnectionProfile>,
    pub ldap: Ldap,
    pub server: Arc<ServerInfo>,
    pub schema: Arc<ArcSwap<DirectorySchema>>,
    /// Incremented on every (re)connect; used to make reconnects single-flight.
    pub generation: u64,
    /// Set when an in-flight write fails ambiguously so the next op reconnects without probing.
    broken: Arc<AtomicBool>,
    /// In-memory only; never serialized, logged, or returned to the webview (G3.8).
    bind_password: Option<Arc<str>>,
}

pub struct SessionPool {
    sessions: DashMap<String, Arc<LdapSession>>,
    reconnect_locks: DashMap<String, Arc<AsyncMutex<()>>>,
    generation: AtomicU64,
}

fn cas_session_entry<T>(
    map: &DashMap<String, Arc<T>>,
    key: &str,
    stale: &Arc<T>,
    fresh: Arc<T>,
) -> Result<(Arc<T>, bool), ()> {
    match map.entry(key.to_string()) {
        dashmap::mapref::entry::Entry::Occupied(mut slot) => {
            if Arc::ptr_eq(slot.get(), stale) {
                slot.insert(Arc::clone(&fresh));
                Ok((fresh, true))
            } else {
                Ok((Arc::clone(slot.get()), false))
            }
        }
        dashmap::mapref::entry::Entry::Vacant(_) => Err(()),
    }
}

impl Default for SessionPool {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionPool {
    pub fn new() -> Self {
        Self {
            sessions: DashMap::new(),
            reconnect_locks: DashMap::new(),
            generation: AtomicU64::new(0),
        }
    }

    /// Clones the session handle immediately so no DashMap lock is ever held across an `.await` (G3.1).
    pub fn get_session(&self, conn_id: &str) -> Result<LdapSession, DirError> {
        self.get_session_arc(conn_id).map(|s| (*s).clone())
    }

    fn get_session_arc(&self, conn_id: &str) -> Result<Arc<LdapSession>, DirError> {
        self.sessions
            .get(conn_id)
            .map(|s| Arc::clone(s.value()))
            .ok_or_else(|| DirError::NotConnected(conn_id.to_string()))
    }

    pub fn is_connected(&self, conn_id: &str) -> bool {
        self.sessions.contains_key(conn_id)
    }

    /// Owned snapshot of the cached schema (safe to hold across `.await`).
    pub fn schema(&self, conn_id: &str) -> Result<Arc<DirectorySchema>, DirError> {
        Ok(self.get_session(conn_id)?.schema.load_full())
    }

    pub fn ensure_writable(&self, conn_id: &str) -> Result<(), DirError> {
        ensure_writable(&self.get_session(conn_id)?)
    }

    /// Updates the in-memory Read-Only Lock of a live session (storage is updated by the caller).
    pub fn set_read_only(&self, conn_id: &str, read_only: bool) -> Result<(), DirError> {
        let mut entry = self
            .sessions
            .get_mut(conn_id)
            .ok_or_else(|| DirError::NotConnected(conn_id.to_string()))?;
        let mut updated = (**entry).clone();
        let mut profile = (*updated.profile).clone();
        profile.read_only = read_only;
        updated.profile = Arc::new(profile);
        *entry = Arc::new(updated);
        Ok(())
    }

    fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Connects, binds, discovers RootDSE + schema, and registers the session under `profile.id`.
    pub async fn connect(
        &self,
        profile: ConnectionProfile,
        password: Option<String>,
    ) -> Result<ServerInfo, DirError> {
        let password: Option<Arc<str>> = password.filter(|p| !p.is_empty()).map(Arc::from);
        let (ldap, server, schema) = open_and_discover(&profile, password.as_deref()).await?;
        let info = server.clone();
        let session = Arc::new(LdapSession {
            profile: Arc::new(profile),
            ldap,
            server: Arc::new(server),
            schema: Arc::new(ArcSwap::from_pointee(schema)),
            generation: self.next_generation(),
            broken: Arc::new(AtomicBool::new(false)),
            bind_password: password,
        });
        let id = session.profile.id.clone();
        if let Some(previous) = self.sessions.insert(id, session) {
            let mut ldap = previous.ldap.clone();
            tokio::spawn(async move {
                let _ = ldap.unbind().await;
            });
        }
        Ok(info)
    }

    pub async fn disconnect(&self, conn_id: &str) {
        let removed = self.sessions.remove(conn_id);
        self.reconnect_locks.remove(conn_id);
        if let Some((_, session)) = removed {
            let mut ldap = session.ldap.clone();
            let _ = tokio::time::timeout(Duration::from_secs(2), ldap.unbind()).await;
        }
    }

    /// Returns a session whose connection is open, reconnecting first if the driver has stopped
    /// or was marked broken after an ambiguous write failure.
    pub async fn live_session(&self, conn_id: &str) -> Result<LdapSession, DirError> {
        self.live_session_arc(conn_id).await.map(|s| (*s).clone())
    }

    async fn live_session_arc(&self, conn_id: &str) -> Result<Arc<LdapSession>, DirError> {
        let mut session = self.get_session_arc(conn_id)?;
        if session.broken.load(Ordering::Acquire) || session.ldap.clone().is_closed() {
            session = self.reconnect(conn_id, &session).await?;
        }
        Ok(session)
    }

    /// Single-flight reconnect: concurrent callers share one reconnect per generation (Section 8.1).
    async fn reconnect(
        &self,
        conn_id: &str,
        stale: &Arc<LdapSession>,
    ) -> Result<Arc<LdapSession>, DirError> {
        let lock = self
            .reconnect_locks
            .entry(conn_id.to_string())
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone();
        let _guard = lock.lock().await;

        let current = self.get_session_arc(conn_id)?;
        if current.generation != stale.generation {
            return Ok(current);
        }
        let (ldap, server, schema) =
            open_and_discover(&current.profile, current.bind_password.as_deref()).await?;
        let fresh = Arc::new(LdapSession {
            profile: current.profile.clone(),
            ldap,
            server: Arc::new(server),
            schema: current.schema.clone(),
            generation: self.next_generation(),
            broken: Arc::new(AtomicBool::new(false)),
            bind_password: current.bind_password.clone(),
        });
        match cas_session_entry(&self.sessions, conn_id, &current, Arc::clone(&fresh)) {
            Ok((installed, true)) => {
                current.schema.store(Arc::new(schema));
                Ok(installed)
            }
            Ok((winner, false)) => {
                let mut orphan = fresh.ldap.clone();
                tokio::spawn(async move {
                    let _ = orphan.unbind().await;
                });
                Ok(winner)
            }
            Err(()) => {
                let mut orphan = fresh.ldap.clone();
                tokio::spawn(async move {
                    let _ = orphan.unbind().await;
                });
                Err(DirError::NotConnected(conn_id.to_string()))
            }
        }
    }

    /// Runs a read operation, transparently reconnecting and retrying once on a dropped connection.
    pub async fn with_read_retry<T, F, Fut>(&self, conn_id: &str, op: F) -> Result<T, DirError>
    where
        F: Fn(LdapSession) -> Fut,
        Fut: Future<Output = Result<T, DirError>>,
    {
        let session = self.live_session_arc(conn_id).await?;
        let result = op((*session).clone()).await;
        // Classify without keeping a borrow of `result` alive across the probe's `.await`.
        let timed_out = matches!(result, Err(DirError::Ldap(LdapError::Timeout { .. })));
        let lost = matches!(&result, Err(DirError::Ldap(e)) if is_connection_lost(e));
        let retry = if timed_out {
            !probe(session.ldap.clone()).await
        } else {
            lost
        };
        if !retry {
            return result;
        }
        let fresh = self.reconnect(conn_id, &session).await?;
        op((*fresh).clone()).await
    }

    /// Runs a write operation: enforces the Read-Only Lock first and never blindly retries a write
    /// that may have reached the server (Section 8.1, G3.6).
    pub async fn with_write<T, F, Fut>(&self, conn_id: &str, op: F) -> Result<T, DirError>
    where
        F: Fn(LdapSession) -> Fut,
        Fut: Future<Output = Result<T, DirError>>,
    {
        ensure_writable(&self.get_session(conn_id)?)?;
        let session = self.live_session_arc(conn_id).await?;
        ensure_writable(&session)?;
        let result = op((*session).clone()).await;
        let (unsent, lost) = match &result {
            Err(DirError::Ldap(e)) => (
                is_request_unsent(e),
                is_connection_lost(e) || matches!(e, LdapError::Timeout { .. }),
            ),
            _ => (false, false),
        };
        if unsent {
            let fresh = self.reconnect(conn_id, &session).await?;
            ensure_writable(&fresh)?;
            return op((*fresh).clone()).await;
        }
        if lost {
            session.broken.store(true, Ordering::Release);
            return Err(DirError::WriteOutcomeUnknown);
        }
        result
    }

    /// Fetches immediate children with the Paged Results control, isolating AD referrals.
    pub async fn fetch_children(
        &self,
        conn_id: &str,
        parent_dn: &str,
        cookie_b64: Option<String>,
    ) -> Result<PageResult, DirError> {
        let cookie = match cookie_b64.as_deref() {
            Some(c) if !c.is_empty() => B64.decode(c).map_err(|_| DirError::InvalidCookie)?,
            _ => Vec::new(),
        };
        let cookie = &cookie;
        self.with_read_retry(conn_id, move |mut s| async move {
            let size = s.profile.page_size.clamp(MIN_PAGE_SIZE, MAX_PAGE_SIZE);
            let mut stream = s
                .ldap
                .with_timeout(OP_TIMEOUT)
                .with_controls(PagedResults {
                    size,
                    cookie: cookie.clone(),
                })
                .streaming_search(
                    parent_dn,
                    Scope::OneLevel,
                    "(objectClass=*)",
                    vec!["objectClass", "hasSubordinates", "numSubordinates"],
                )
                .await?;
            let mut items = Vec::new();
            while let Some(entry) = stream.next().await? {
                items.push(entry);
            }
            let result = stream.finish().await;
            page_from_results(items, result)
        })
        .await
    }

    /// Fetches all attributes of one entry (binary-safe, AD range loop, schema badges, decoders).
    pub async fn get_entry(
        &self,
        conn_id: &str,
        dn: &str,
        include_operational: bool,
    ) -> Result<Vec<LdapAttribute>, DirError> {
        validate_dn(dn)?;
        self.with_read_retry(conn_id, move |s| read_entry(s, dn, include_operational))
            .await
    }

    /// Re-reads `subschemaSubentry` and atomically swaps the cached schema.
    pub async fn refresh_schema(&self, conn_id: &str) -> Result<(), DirError> {
        let schema = self
            .with_read_retry(conn_id, |mut s| async move {
                let dn = s.server.subschema_dn.clone();
                load_schema(&mut s.ldap, dn.as_deref()).await
            })
            .await?;
        self.get_session(conn_id)?.schema.store(Arc::new(schema));
        Ok(())
    }

    /// Enforces the Read-Only Lock and protected-attribute rules in Rust before modifying an entry.
    pub async fn modify_entry(
        &self,
        conn_id: &str,
        dn: &str,
        mods: Vec<AttrMod>,
    ) -> Result<(), DirError> {
        validate_dn(dn)?;
        if mods.is_empty() {
            return Ok(());
        }
        for m in &mods {
            validate_attribute_name(&m.name)?;
            if m.op == AttrModOp::Add && m.values.is_empty() {
                return Err(DirError::InvalidInput(format!(
                    "'add' for '{}' requires at least one value",
                    m.name
                )));
            }
        }
        let mods = &mods;
        self.with_write(conn_id, move |mut s| async move {
            let schema = s.schema.load_full();
            if let Some(bad) = mods.iter().find(|m| is_protected(&schema, &m.name)) {
                return Err(DirError::ProtectedAttribute(bad.name.clone()));
            }
            let ldap_mods: Vec<Mod<Vec<u8>>> = mods.iter().map(to_ldap_mod).collect();
            s.ldap
                .with_timeout(OP_TIMEOUT)
                .modify(dn, ldap_mods)
                .await?
                .success()?;
            Ok(())
        })
        .await
    }
}

// ============================================================================
// Connection setup & discovery
// ============================================================================

fn ensure_writable(session: &LdapSession) -> Result<(), DirError> {
    if session.profile.read_only {
        Err(DirError::ReadOnlyViolation(session.profile.name.clone()))
    } else {
        Ok(())
    }
}

fn is_connection_lost(e: &LdapError) -> bool {
    matches!(
        e,
        LdapError::Io { .. }
            | LdapError::OpSend { .. }
            | LdapError::ResultRecv { .. }
            | LdapError::IdScrubSend { .. }
            | LdapError::EndOfStream
    )
}

fn is_request_unsent(e: &LdapError) -> bool {
    matches!(e, LdapError::OpSend { .. })
}

async fn probe(mut ldap: Ldap) -> bool {
    match ldap
        .with_timeout(PROBE_TIMEOUT)
        .search("", Scope::Base, "(objectClass=*)", vec!["1.1"])
        .await
    {
        Ok(SearchResult(_, result)) => result.rc == 0,
        Err(_) => false,
    }
}

/// Wraps IPv6 literals in brackets for LDAP URLs (`::1` -> `[::1]`).
pub fn host_for_url(host: &str) -> String {
    let host = host.trim();
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

fn validate_endpoint(profile: &ConnectionProfile) -> Result<(), DirError> {
    let host = profile.host.trim();
    if host.is_empty()
        || host
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '@'))
    {
        return Err(DirError::InvalidInput(format!(
            "Invalid host '{}'",
            profile.host
        )));
    }
    if profile.port == 0 {
        return Err(DirError::InvalidInput(
            "Port must be between 1 and 65535".into(),
        ));
    }
    Ok(())
}

async fn open_and_discover(
    profile: &ConnectionProfile,
    password: Option<&str>,
) -> Result<(Ldap, ServerInfo, DirectorySchema), DirError> {
    tokio::time::timeout(CONNECT_BUDGET, discover(profile, password))
        .await
        .map_err(|_| DirError::Timeout)?
}

async fn discover(
    profile: &ConnectionProfile,
    password: Option<&str>,
) -> Result<(Ldap, ServerInfo, DirectorySchema), DirError> {
    validate_endpoint(profile)?;
    let bind_dn = profile
        .bind_dn
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty());
    let bind_password = match (bind_dn, password) {
        (Some(_), Some(pw)) if !pw.is_empty() => Some(pw),
        (Some(_), _) => {
            return Err(DirError::InvalidInput(
                "A password is required when a Bind DN is set (an empty password would perform an unauthenticated bind)".into(),
            ));
        }
        (None, _) => None,
    };

    let mut tls = TlsConnector::builder();
    if profile.trust_self_signed {
        tls.danger_accept_invalid_certs(true);
        tls.danger_accept_invalid_hostnames(true);
    }
    if let Some(pem) = profile
        .custom_ca_pem
        .as_deref()
        .filter(|p| !p.trim().is_empty())
    {
        tls.add_root_certificate(Certificate::from_pem(pem.as_bytes())?);
    }
    let connector = tls.build()?;

    let mut settings = LdapConnSettings::new()
        .set_connector(connector)
        .set_conn_timeout(CONNECT_TIMEOUT);
    if profile.security == SecurityMode::StartTls {
        settings = settings.set_starttls(true);
    }
    let scheme = if profile.security == SecurityMode::Ldaps {
        "ldaps"
    } else {
        "ldap"
    };
    let url = format!(
        "{scheme}://{}:{}",
        host_for_url(&profile.host),
        profile.port
    );

    let (conn, mut ldap) = LdapConnAsync::with_settings(settings, &url).await?;
    tokio::spawn(async move {
        if let Err(e) = conn.drive().await {
            eprintln!("[dirlite] LDAP connection driver stopped: {e}");
        }
    });

    if let (Some(dn), Some(pw)) = (bind_dn, bind_password) {
        ldap.with_timeout(OP_TIMEOUT)
            .simple_bind(dn, pw)
            .await?
            .success()?;
    }

    let mut server = read_root_dse(&mut ldap).await?;
    let schema = load_schema(&mut ldap, server.subschema_dn.as_deref())
        .await
        .unwrap_or_default();
    server.roots = match profile.base_dn.as_deref().map(str::trim) {
        Some(base) if !base.is_empty() => vec![base.to_string()],
        _ => server.naming_contexts.clone(),
    };
    Ok((ldap, server, schema))
}

async fn read_root_dse(ldap: &mut Ldap) -> Result<ServerInfo, DirError> {
    let (items, _) = ldap
        .with_timeout(OP_TIMEOUT)
        .search(
            "",
            Scope::Base,
            "(objectClass=*)",
            vec![
                "namingContexts",
                "subschemaSubentry",
                "vendorName",
                "vendorVersion",
                "supportedControl",
                "supportedCapabilities",
            ],
        )
        .await?
        .success()?;
    let mut info = ServerInfo::default();
    if let Some(entry) = first_entry(items) {
        info.naming_contexts = attr_ci(&entry, "namingContexts")
            .cloned()
            .unwrap_or_default();
        info.subschema_dn = first_value(&entry, "subschemaSubentry");
        info.vendor_name = first_value(&entry, "vendorName");
        info.vendor_version = first_value(&entry, "vendorVersion");
        info.supports_paged_results = attr_ci(&entry, "supportedControl")
            .is_some_and(|v| v.iter().any(|c| c == OID_PAGED_RESULTS));
        info.is_active_directory = attr_ci(&entry, "supportedCapabilities")
            .is_some_and(|v| v.iter().any(|c| c == OID_AD_CAPABILITY));
        if info.is_active_directory && info.vendor_name.is_none() {
            info.vendor_name = Some("Microsoft Active Directory".into());
        }
    }
    Ok(info)
}

async fn load_schema(
    ldap: &mut Ldap,
    subschema_dn: Option<&str>,
) -> Result<DirectorySchema, DirError> {
    let Some(dn) = subschema_dn else {
        return Ok(DirectorySchema::default());
    };
    let (items, _) = ldap
        .with_timeout(OP_TIMEOUT)
        .search(
            dn,
            Scope::Base,
            "(objectClass=subschema)",
            vec!["objectClasses", "attributeTypes"],
        )
        .await?
        .success()?;
    Ok(match first_entry(items) {
        Some(entry) => DirectorySchema::from_subschema(
            &attr_ci(&entry, "objectClasses")
                .cloned()
                .unwrap_or_default(),
            &attr_ci(&entry, "attributeTypes")
                .cloned()
                .unwrap_or_default(),
        ),
        None => DirectorySchema::default(),
    })
}

// ============================================================================
// Result handling helpers
// ============================================================================

/// First real entry of a result set (skips referrals/intermediates, which `construct` would panic on).
pub fn first_entry(items: Vec<ResultEntry>) -> Option<SearchEntry> {
    items
        .into_iter()
        .find(|e| !e.is_ref() && !e.is_intermediate())
        .map(SearchEntry::construct)
}

/// Case-insensitive attribute lookup (389ds may return `objectclass`).
pub fn attr_ci<'a>(entry: &'a SearchEntry, name: &str) -> Option<&'a Vec<String>> {
    entry
        .attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v)
}

fn first_value(entry: &SearchEntry, name: &str) -> Option<String> {
    attr_ci(entry, name).and_then(|v| v.first()).cloned()
}

fn page_from_results(items: Vec<ResultEntry>, result: LdapResult) -> Result<PageResult, DirError> {
    let mut nodes = Vec::with_capacity(items.len());
    for item in items {
        if item.is_intermediate() {
            continue;
        }
        if item.is_ref() {
            // Render AD SearchResultReferences (e.g., DomainDnsZones) as link nodes instead of hanging
            nodes.extend(ldap3::parse_refs(item.0).into_iter().map(referral_node));
            continue;
        }
        let entry = SearchEntry::construct(item);
        let classes = attr_ci(&entry, "objectClass").cloned().unwrap_or_default();
        nodes.push(TreeNode {
            icon_type: infer_icon(&classes),
            rdn: extract_first_rdn(&entry.dn),
            has_children: detect_has_children(&entry),
            object_classes: classes,
            dn: entry.dn,
            is_referral: false,
        });
    }

    let size_limit_exceeded = match result.rc {
        0 => false,
        4 => true,
        10 => {
            nodes.extend(result.refs.iter().cloned().map(referral_node));
            false
        }
        _ => return Err(DirError::Ldap(LdapError::from(result))),
    };

    let mut next_cookie = None;
    for ctrl in &result.ctrls {
        if let Control(Some(ControlType::PagedResults), raw) = ctrl {
            let paged: PagedResults = raw.parse();
            if !paged.cookie.is_empty() {
                next_cookie = Some(B64.encode(&paged.cookie));
            }
        }
    }

    nodes.sort_by_cached_key(|n| n.rdn.to_lowercase());
    Ok(PageResult {
        has_more: next_cookie.is_some(),
        next_cookie,
        nodes,
        size_limit_exceeded,
    })
}

fn referral_node(uri: String) -> TreeNode {
    TreeNode {
        dn: uri.clone(),
        rdn: uri,
        object_classes: vec!["referral".into()],
        has_children: false,
        is_referral: true,
        icon_type: "referral".into(),
    }
}

fn detect_has_children(entry: &SearchEntry) -> bool {
    if let Some(v) = first_value(entry, "hasSubordinates") {
        return v.eq_ignore_ascii_case("TRUE");
    }
    if let Some(v) = first_value(entry, "numSubordinates") {
        return v.trim().parse::<u64>().map(|n| n > 0).unwrap_or(true);
    }
    true // AD exposes neither attribute: let the user expand
}

#[derive(Default)]
struct MergedAttributes {
    index: HashMap<String, usize>,
    items: Vec<(String, Vec<RawValue>)>,
}

impl MergedAttributes {
    fn push(&mut self, name: String, values: Vec<RawValue>) {
        let key = name.to_ascii_lowercase();
        match self.index.get(&key) {
            Some(&i) => self.items[i].1.extend(values),
            None => {
                self.index.insert(key, self.items.len());
                self.items.push((name, values));
            }
        }
    }
}

/// Converts a `SearchEntry` into raw values, enforcing binary handling (G3.3, Section 8.5).
pub fn entry_values(entry: SearchEntry, schema: &DirectorySchema) -> Vec<(String, Vec<RawValue>)> {
    let mut out = Vec::with_capacity(entry.attrs.len() + entry.bin_attrs.len());
    // 1. Always process `bin_attrs` first: these bytes are not valid UTF-8.
    for (name, values) in entry.bin_attrs {
        out.push((name, values.into_iter().map(RawValue::Binary).collect()));
    }
    // 2. Text attributes; known-binary names and binary syntaxes are converted back losslessly.
    for (name, values) in entry.attrs {
        let force_binary =
            is_known_binary_attribute(&name) || schema.is_binary_syntax(base_attr_name(&name));
        let raw = values
            .into_iter()
            .map(|v| {
                if force_binary {
                    RawValue::Binary(v.into_bytes())
                } else {
                    RawValue::Text(v)
                }
            })
            .collect();
        out.push((name, raw));
    }
    out
}

/// Reads one entry. `pub(crate)` so `mutate.rs` can take before/after snapshots.
pub(crate) async fn read_entry(
    mut s: LdapSession,
    dn: &str,
    include_operational: bool,
) -> Result<Vec<LdapAttribute>, DirError> {
    let mut requested: Vec<&str> = vec!["*"];
    if include_operational {
        requested.push("+");
        if s.server.is_active_directory {
            requested.extend_from_slice(AD_CONSTRUCTED_ATTRS);
        }
    }
    let (items, _) = s
        .ldap
        .with_timeout(OP_TIMEOUT)
        .search(dn, Scope::Base, "(objectClass=*)", requested)
        .await?
        .success()?;
    let Some(entry) = first_entry(items) else {
        return Ok(Vec::new());
    };

    let schema = s.schema.load_full();
    let object_classes = attr_ci(&entry, "objectClass").cloned().unwrap_or_default();
    let must: HashSet<String> = schema
        .resolve_effective_attributes(&object_classes)
        .must_attributes
        .iter()
        .map(|a| a.to_ascii_lowercase())
        .collect();

    let mut merged = MergedAttributes::default();
    let mut ranged: Vec<(String, usize)> = Vec::new();
    for (raw_name, values) in entry_values(entry, &schema) {
        if has_malformed_ad_range(&raw_name) {
            return Err(DirError::InvalidInput(format!(
                "Malformed AD range option in '{raw_name}'"
            )));
        }
        let (name, next) = parse_ad_range(&raw_name);
        if let Some(start) = next {
            ranged.push((name.clone(), start));
        }
        merged.push(name, values);
    }
    // Loop to fetch remaining slices of huge AD attributes (e.g., 10,000-member groups)
    for (name, start) in ranged {
        let rest = fetch_remaining_range(&mut s.ldap, dn, &name, start, &schema).await?;
        merged.push(name, rest);
    }

    let mut result: Vec<LdapAttribute> = merged
        .items
        .into_iter()
        .map(|(name, values)| {
            let base = base_attr_name(&name);
            let is_binary = values.iter().any(|v| matches!(v, RawValue::Binary(_)));
            let is_operational = is_known_operational(base) || schema.is_attribute_readonly(base);
            LdapAttribute {
                must_contain: must.contains(&base.to_ascii_lowercase()),
                is_readonly: is_operational || is_binary,
                is_operational,
                is_binary,
                values: values.into_iter().map(to_attribute_value).collect(),
                name,
            }
        })
        .collect();
    ad_codec::enrich_attributes(&mut result);
    result.sort_by_cached_key(|a| a.name.to_ascii_lowercase());
    Ok(result)
}

fn append_range_page(
    out: &mut Vec<RawValue>,
    start: usize,
    bounds: Option<(usize, Option<usize>)>,
    values: Vec<RawValue>,
) -> Result<Option<usize>, DirError> {
    match bounds {
        Some((low, next)) => {
            if low > start {
                return Err(DirError::InvalidInput(format!(
                    "Unexpected AD range gap: requested {start}, received {low}"
                )));
            }
            let skip = start - low;
            out.extend(values.into_iter().skip(skip));
            match next {
                Some(n) if n > start => Ok(Some(n)),
                Some(n) => Err(DirError::InvalidInput(format!(
                    "Non-advancing AD range response: requested {start}, next {n}"
                ))),
                None => Ok(None),
            }
        }
        None => {
            out.extend(values);
            Ok(None)
        }
    }
}

async fn fetch_remaining_range(
    ldap: &mut Ldap,
    dn: &str,
    attr: &str,
    mut start: usize,
    schema: &DirectorySchema,
) -> Result<Vec<RawValue>, DirError> {
    let mut out = Vec::new();
    let mut completed = false;
    for _ in 0..RANGE_LOOP_MAX_PAGES {
        let query = format!("{attr};range={start}-*");
        let (items, _) = ldap
            .with_timeout(OP_TIMEOUT)
            .search(dn, Scope::Base, "(objectClass=*)", vec![query.as_str()])
            .await?
            .success()?;
        let Some(page) = first_entry(items) else {
            completed = true;
            break;
        };
        let mut next = None;
        let mut fetched_any = false;
        for (raw_name, values) in entry_values(page, schema) {
            if has_malformed_ad_range(&raw_name) {
                return Err(DirError::InvalidInput(format!(
                    "Malformed AD range option in '{raw_name}'"
                )));
            }
            let (name, bounds) = parse_ad_range_bounds(&raw_name);
            if name.eq_ignore_ascii_case(attr) {
                fetched_any = true;
                next = append_range_page(&mut out, start, bounds, values)?;
            }
        }
        match next {
            Some(n) if fetched_any => start = n,
            _ => {
                completed = true;
                break; // Reached ;range=X-* end marker
            }
        }
    }
    if !completed {
        return Err(DirError::InvalidInput(format!(
            "Ranged attribute retrieval exceeded {RANGE_LOOP_MAX_PAGES} pages without completing"
        )));
    }
    Ok(out)
}

fn to_attribute_value(raw: RawValue) -> AttributeValue {
    let display_text = match &raw {
        RawValue::Text(text) => text.clone(),
        RawValue::Binary(bytes) => format!("<Binary {} bytes>", bytes.len()),
    };
    AttributeValue {
        raw,
        display_text,
        decoded_hint: None,
    }
}

fn to_ldap_mod(m: &AttrMod) -> Mod<Vec<u8>> {
    let name = m.name.clone().into_bytes();
    let values: HashSet<Vec<u8>> = m.values.iter().map(|v| v.as_bytes().to_vec()).collect();
    match m.op {
        AttrModOp::Add => Mod::Add(name, values),
        AttrModOp::Delete => Mod::Delete(name, values),
        AttrModOp::Replace => Mod::Replace(name, values),
    }
}

/// True for operational or `NO-USER-MODIFICATION` attributes, which DirLite never writes (G3.6).
pub fn is_protected(schema: &DirectorySchema, attr: &str) -> bool {
    let base = base_attr_name(attr);
    is_known_operational(base) || schema.is_attribute_readonly(base)
}

// ============================================================================
// Attribute & DN utilities (RFC 4512 / RFC 4514)
// ============================================================================

/// Attribute description without options: `member;range=0-1499` -> `member`.
pub fn base_attr_name(name: &str) -> &str {
    name.split(';').next().unwrap_or(name)
}

/// Parses AD `member;range=0-1499` -> ("member", Some((0, Some(1500))));
/// `member;range=1500-*` -> ("member", Some((1500, None))).
/// Rejects inverted bounds (`low > end`) and `usize::MAX` end overflow.
fn parse_ad_range_bounds(attr: &str) -> (String, Option<(usize, Option<usize>)>) {
    let mut kept: Vec<&str> = Vec::new();
    let mut bounds = None;
    for (i, part) in attr.split(';').enumerate() {
        let is_range = i > 0
            && part
                .get(..6)
                .is_some_and(|p| p.eq_ignore_ascii_case("range="));
        if is_range {
            if let Some((low, end)) = part[6..].split_once('-')
                && let Ok(low_idx) = low.parse::<usize>()
            {
                if end == "*" {
                    bounds = Some((low_idx, None));
                } else if let Ok(end_idx) = end.parse::<usize>()
                    && low_idx <= end_idx
                    && let Some(next_start) = end_idx.checked_add(1)
                {
                    bounds = Some((low_idx, Some(next_start)));
                }
            }
            continue;
        }
        kept.push(part);
    }
    (kept.join(";"), bounds)
}

/// True when `attr_desc` carries a `;range=` option that failed to parse cleanly.
fn has_malformed_ad_range(attr_desc: &str) -> bool {
    let has_range_option = attr_desc.split(';').skip(1).any(|part| {
        part.get(..6)
            .is_some_and(|p| p.eq_ignore_ascii_case("range="))
    });
    has_range_option && parse_ad_range_bounds(attr_desc).1.is_none()
}

/// Parses AD `member;range=0-1499` -> ("member", Some(1500)); `member;range=1500-*` -> ("member", None).
/// Only the `range=` option is removed; other options such as `;lang-en` are kept.
pub fn parse_ad_range(attr: &str) -> (String, Option<usize>) {
    let (name, bounds) = parse_ad_range_bounds(attr);
    (name, bounds.and_then(|(_, next)| next))
}

pub fn is_known_operational(attr: &str) -> bool {
    matches!(
        base_attr_name(attr).to_ascii_lowercase().as_str(),
        "createtimestamp"
            | "modifytimestamp"
            | "creatorsname"
            | "modifiersname"
            | "entryuuid"
            | "entrydn"
            | "entrycsn"
            | "hassubordinates"
            | "numsubordinates"
            | "subschemasubentry"
            | "structuralobjectclass"
            | "usncreated"
            | "usnchanged"
            | "whencreated"
            | "whenchanged"
            | "distinguishedname"
            | "objectguid"
            | "objectsid"
            | "memberof"
            | "tokengroups"
            | "pwdchangedtime"
    )
}

/// Attributes whose values are binary even when they happen to be valid UTF-8 (Section 8.5).
pub fn is_known_binary_attribute(name: &str) -> bool {
    if name
        .split(';')
        .skip(1)
        .any(|opt| opt.eq_ignore_ascii_case("binary"))
    {
        return true;
    }
    matches!(
        base_attr_name(name).to_ascii_lowercase().as_str(),
        "objectsid"
            | "objectguid"
            | "sidhistory"
            | "tokengroups"
            | "tokengroupsglobalanduniversal"
            | "tokengroupsnogcacceptable"
            | "securityidentifier"
            | "msds-generationid"
            | "msexchmailboxguid"
            | "msexchmasteraccountsid"
            | "msds-allowedtoactonbehalfofotheridentity"
            | "ntsecuritydescriptor"
            | "logonhours"
            | "jpegphoto"
            | "thumbnailphoto"
            | "photo"
            | "usercertificate"
            | "cacertificate"
            | "usersmimecertificate"
            | "userpkcs12"
            | "certificaterevocationlist"
            | "authorityrevocationlist"
            | "crosscertificatepair"
            | "msds-managedpassword"
            | "repluptodatevector"
            | "replpropertymetadata"
    )
}

pub fn infer_icon(classes: &[String]) -> String {
    for c in classes {
        match c.to_ascii_lowercase().as_str() {
            "organizationalunit" | "container" | "builtindomain" => return "ou".into(),
            "computer" => return "computer".into(),
            "group" | "groupofnames" | "groupofuniquenames" | "posixgroup" => {
                return "group".into();
            }
            "person" | "inetorgperson" | "user" => return "user".into(),
            "domain" | "domaindns" | "dcobject" => return "domain".into(),
            _ => {}
        }
    }
    "generic".into()
}

/// RFC 4512 attribute description: `descr` or numeric OID, optionally with `;options`.
pub fn validate_attribute_name(name: &str) -> Result<(), DirError> {
    let mut parts = name.split(';');
    let base = parts.next().unwrap_or("");
    let descr_ok = base.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && base.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let oid_ok = base.contains('.')
        && base
            .split('.')
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    let options_ok =
        parts.all(|o| !o.is_empty() && o.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    if (descr_ok || oid_ok) && options_ok {
        Ok(())
    } else {
        Err(DirError::InvalidInput(format!(
            "Invalid attribute name '{name}'"
        )))
    }
}

pub fn validate_dn(dn: &str) -> Result<(), DirError> {
    if dn.trim().is_empty() || dn.len() > 8192 || dn.contains('\0') {
        return Err(DirError::InvalidInput(format!("Invalid DN '{dn}'")));
    }
    Ok(())
}

/// Trims surrounding spaces but keeps an escaped trailing space (`cn=a\ `).
fn trim_rdn(s: &str) -> &str {
    let s = s.trim_start();
    let bytes = s.as_bytes();
    let mut end = s.len();
    while end > 0 && bytes[end - 1] == b' ' {
        let backslashes = bytes[..end - 1]
            .iter()
            .rev()
            .take_while(|&&b| b == b'\\')
            .count();
        if backslashes % 2 == 1 {
            break;
        }
        end -= 1;
    }
    &s[..end]
}

/// Splits on `sep` while honoring `\` escapes (RFC 4514). Escapes are preserved in the output.
fn split_unescaped(s: &str, sep: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            current.push(ch);
            escaped = true;
        } else if ch == sep {
            parts.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    parts.push(current);
    parts
}

/// All RDNs of a DN, escape-aware: `cn=Doe\, Jane,ou=Users` -> [`cn=Doe\, Jane`, `ou=Users`].
pub fn split_dn(dn: &str) -> Vec<String> {
    split_unescaped(dn, ',')
        .iter()
        .map(|r| trim_rdn(r).to_string())
        .filter(|r| !r.is_empty())
        .collect()
}

/// RFC 4514-aware first-RDN extractor that does not split on escaped commas (`\,`).
pub fn extract_first_rdn(dn: &str) -> String {
    split_dn(dn).into_iter().next().unwrap_or_default()
}

/// Parent DN, or `None` for a single-RDN DN.
pub fn parent_dn(dn: &str) -> Option<String> {
    let parts = split_dn(dn);
    if parts.len() < 2 {
        None
    } else {
        Some(parts[1..].join(","))
    }
}

pub fn dn_depth(dn: &str) -> usize {
    split_dn(dn).len()
}

/// Comparison key for DNs: RDNs trimmed, attribute names and values lowercased.
pub fn normalize_dn(dn: &str) -> String {
    split_dn(dn)
        .iter()
        .map(|rdn| match rdn.split_once('=') {
            Some((a, v)) => format!(
                "{}={}",
                a.trim().to_ascii_lowercase(),
                trim_rdn(v).to_lowercase()
            ),
            None => rdn.to_lowercase(),
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn hex_val(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => 0,
    }
}

/// Decodes RFC 4514 escapes in an attribute value (`\2c` -> `,`, `\,` -> `,`, `\C3\A9` -> `é`).
pub fn unescape_dn_value(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            if i + 2 < bytes.len()
                && bytes[i + 1].is_ascii_hexdigit()
                && bytes[i + 2].is_ascii_hexdigit()
            {
                out.push((hex_val(bytes[i + 1]) << 4) | hex_val(bytes[i + 2]));
                i += 3;
            } else {
                out.push(bytes[i + 1]);
                i += 2;
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Splits a (possibly multi-valued) RDN into unescaped (attribute, value) pairs.
pub fn split_rdn_components(rdn: &str) -> Vec<(String, String)> {
    split_unescaped(rdn, '+')
        .iter()
        .filter_map(|part| {
            part.split_once('=')
                .map(|(attr, value)| (attr.trim().to_string(), unescape_dn_value(trim_rdn(value))))
        })
        .collect()
}

/// Composes an RDN with RFC 4514 escaping of the value (G3.5).
pub fn build_rdn(attr: &str, value: &str) -> Result<String, DirError> {
    let attr = attr.trim();
    if attr.contains(';') {
        return Err(DirError::InvalidInput(format!(
            "RDN attribute '{attr}' must not carry options"
        )));
    }
    validate_attribute_name(attr)?;
    if value.is_empty() {
        return Err(DirError::InvalidInput("RDN value must not be empty".into()));
    }
    Ok(format!("{}={}", attr, ldap3::dn_escape(value)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rdn_extraction_respects_escapes() {
        assert_eq!(
            extract_first_rdn("cn=Doe\\, Jane,ou=Users,dc=corp"),
            "cn=Doe\\, Jane"
        );
        assert_eq!(extract_first_rdn("cn=a\\\\,ou=x"), "cn=a\\\\");
        assert_eq!(extract_first_rdn("cn=a\\ ,dc=x"), "cn=a\\ ");
        assert_eq!(extract_first_rdn("dc=corp"), "dc=corp");
        assert_eq!(extract_first_rdn("cn=a+uid=b,dc=x"), "cn=a+uid=b");
    }

    #[test]
    fn parent_split_depth_and_normalize() {
        assert_eq!(
            parent_dn("cn=Doe\\, Jane, ou=Users,dc=corp").as_deref(),
            Some("ou=Users,dc=corp")
        );
        assert_eq!(parent_dn("dc=corp"), None);
        assert_eq!(dn_depth("cn=Doe\\, Jane,ou=Users,dc=corp"), 3);
        assert_eq!(
            normalize_dn("CN=Jane , OU=Users,DC=Corp"),
            normalize_dn("cn=jane,ou=users,dc=corp")
        );
    }

    #[test]
    fn rdn_components_are_unescaped() {
        assert_eq!(
            split_rdn_components("cn=Doe\\2c Jane+uid=jdoe"),
            vec![
                ("cn".to_string(), "Doe, Jane".to_string()),
                ("uid".to_string(), "jdoe".to_string())
            ]
        );
        assert_eq!(
            split_rdn_components("cn=caf\\C3\\A9"),
            vec![("cn".to_string(), "café".to_string())]
        );
    }

    #[test]
    fn build_rdn_escapes_per_rfc4514() {
        assert_eq!(build_rdn("cn", "Doe, Jane").unwrap(), "cn=Doe\\2c Jane");
        assert_eq!(build_rdn("cn", " #lead ").unwrap(), "cn=\\20#lead\\20");
        assert_eq!(build_rdn("cn", "a+b=c").unwrap(), "cn=a\\2bb\\3dc");
        assert!(build_rdn("cn;lang-en", "x").is_err());
        assert!(build_rdn("1bad", "x").is_err());
        assert!(build_rdn("cn", "").is_err());
    }

    #[test]
    fn escape_unescape_roundtrip() {
        for v in [
            "Doe, Jane",
            " lead",
            "trail ",
            "#hash",
            "a+b",
            "x\\y",
            "quote\"d",
            "Jürgen",
        ] {
            assert_eq!(unescape_dn_value(&ldap3::dn_escape(v)), v);
        }
    }

    #[test]
    fn attribute_name_validation() {
        assert!(validate_attribute_name("mail").is_ok());
        assert!(validate_attribute_name("msDS-User-Account-Control-Computed").is_ok());
        assert!(validate_attribute_name("userCertificate;binary").is_ok());
        assert!(validate_attribute_name("2.5.4.3").is_ok());
        assert!(validate_attribute_name("").is_err());
        assert!(validate_attribute_name("cn=x").is_err());
        assert!(validate_attribute_name("mail;").is_err());
    }

    #[test]
    fn ad_range_parsing_keeps_other_options() {
        assert_eq!(
            parse_ad_range("member;range=0-1499"),
            ("member".into(), Some(1500))
        );
        assert_eq!(
            parse_ad_range("member;Range=1500-*"),
            ("member".into(), None)
        );
        assert_eq!(
            parse_ad_range(&format!("member;range=0-{}", usize::MAX)),
            ("member".into(), None)
        );
        assert_eq!(
            parse_ad_range("description;lang-en"),
            ("description;lang-en".into(), None)
        );
        assert_eq!(parse_ad_range("cn"), ("cn".into(), None));
    }

    #[test]
    fn ad_range_bounds_valid_overlap_inverted_and_overflow() {
        assert_eq!(
            parse_ad_range_bounds("member;range=0-1499"),
            ("member".into(), Some((0, Some(1500))))
        );
        assert_eq!(
            parse_ad_range_bounds("member;range=1500-*"),
            ("member".into(), Some((1500, None)))
        );
        assert_eq!(
            parse_ad_range_bounds("member;range=10-5"),
            ("member".into(), None)
        );
        assert_eq!(
            parse_ad_range_bounds(&format!("member;range=0-{}", usize::MAX)),
            ("member".into(), None)
        );
    }

    #[test]
    fn append_range_page_skips_overlap_and_rejects_gap_or_stall() {
        let page = vec![
            RawValue::Text("a".into()),
            RawValue::Text("b".into()),
            RawValue::Text("c".into()),
        ];
        let mut out = vec![RawValue::Text("a".into()), RawValue::Text("b".into())];
        let next = append_range_page(&mut out, 2, Some((0, Some(3))), page).unwrap();
        assert_eq!(next, Some(3));
        assert_eq!(
            out,
            vec![
                RawValue::Text("a".into()),
                RawValue::Text("b".into()),
                RawValue::Text("c".into()),
            ]
        );

        let mut gap_out = Vec::new();
        assert!(append_range_page(&mut gap_out, 5, Some((6, Some(10))), vec![]).is_err());

        let mut stall_out = Vec::new();
        assert!(append_range_page(&mut stall_out, 5, Some((2, Some(5))), vec![]).is_err());
    }

    #[test]
    fn cas_session_entry_handles_match_conflict_and_vacant() {
        let map: DashMap<String, Arc<u32>> = DashMap::new();
        let stale = Arc::new(1);
        let fresh = Arc::new(2);
        map.insert("conn".into(), Arc::clone(&stale));

        let (installed, used_fresh) =
            cas_session_entry(&map, "conn", &stale, Arc::clone(&fresh)).unwrap();
        assert!(used_fresh);
        assert!(Arc::ptr_eq(&installed, &fresh));

        let competing = Arc::new(3);
        let (kept, used_competing) = cas_session_entry(&map, "conn", &stale, competing).unwrap();
        assert!(!used_competing);
        assert!(Arc::ptr_eq(&kept, &fresh));

        map.remove("conn");
        assert!(cas_session_entry(&map, "conn", &stale, Arc::new(4)).is_err());
        assert!(!map.contains_key("conn"));
    }

    #[test]
    fn ipv6_hosts_are_bracketed() {
        assert_eq!(host_for_url("::1"), "[::1]");
        assert_eq!(host_for_url("[::1]"), "[::1]");
        assert_eq!(host_for_url(" ad.corp.local "), "ad.corp.local");
    }

    #[test]
    fn well_known_sid_in_text_attrs_is_forced_binary() {
        let sid = vec![1u8, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 32, 2, 0, 0];
        let entry = SearchEntry {
            dn: "cn=Administrators,cn=Builtin,dc=corp".into(),
            attrs: HashMap::from([
                (
                    "objectSid".to_string(),
                    vec![String::from_utf8(sid.clone()).unwrap()],
                ),
                ("cn".to_string(), vec!["Administrators".to_string()]),
            ]),
            bin_attrs: HashMap::new(),
        };
        let values: HashMap<String, Vec<RawValue>> =
            entry_values(entry, &DirectorySchema::default())
                .into_iter()
                .collect();
        assert_eq!(values["objectSid"], vec![RawValue::Binary(sid)]);
        assert_eq!(values["cn"], vec![RawValue::Text("Administrators".into())]);
    }

    #[test]
    fn icons_and_operational_detection() {
        assert_eq!(
            infer_icon(&["top".into(), "organizationalUnit".into()]),
            "ou"
        );
        assert_eq!(infer_icon(&["top".into()]), "generic");
        assert!(is_known_operational("createTimestamp"));
        assert!(is_known_operational("memberOf;range=0-1499"));
        assert!(!is_known_operational("mail"));
        assert!(is_known_binary_attribute("userCertificate;binary"));
        assert!(is_known_binary_attribute("thumbnailPhoto"));
        assert!(!is_known_binary_attribute("mail"));
    }

    #[test]
    fn referral_node_sets_flags_and_extracts_label() {
        for uri in [
            "ldap://remote.corp.local:389/ou=Subsidiary,dc=corp,dc=local??sub",
            "ldap://remote.corp.local/cn=Doe\\, Jane,dc=corp,dc=local",
        ] {
            let node = referral_node(uri.into());
            assert!(node.is_referral);
            assert!(!node.has_children);
            assert_eq!(node.icon_type, "referral");
            assert_eq!(node.dn, uri);
            assert_eq!(node.rdn, uri);
        }
    }

    #[test]
    fn malformed_ad_range_option_is_detected() {
        assert!(has_malformed_ad_range("member;range=10-5"));
        assert!(has_malformed_ad_range(&format!(
            "member;range=0-{}",
            usize::MAX
        )));
        assert!(!has_malformed_ad_range("member;range=0-1499"));
        assert!(!has_malformed_ad_range("member;range=1500-*"));
        assert!(!has_malformed_ad_range("member;binary"));
    }
}
