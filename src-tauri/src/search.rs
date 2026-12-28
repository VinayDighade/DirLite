//! Cancelable streaming searches: Search drawer, LDIF export, and subtree enumeration.

use crate::ad_codec;
use crate::ldap::{
    DirError, MAX_PAGE_SIZE, MIN_PAGE_SIZE, OP_TIMEOUT, SessionPool, base_attr_name, entry_values,
    is_protected, parse_ad_range, validate_attribute_name,
};
use crate::ldif;
use crate::models::{
    LdifAttr, RawValue, SearchEvent, SearchHit, SearchRequest, SearchScope, SearchSummary,
};
use crate::schema::DirectorySchema;
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use dashmap::DashMap;
use ldap3::adapters::PagedResults as PagedAdapter;
use ldap3::{LdapError, Scope, SearchEntry};
use std::collections::BTreeMap;
use std::io::{Seek, Write};
use std::time::Instant;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

const BATCH_SIZE: usize = 200;
pub const MAX_SEARCH_RESULTS: usize = 100_000;

#[derive(Debug, Error)]
pub enum ExportError {
    #[error(transparent)]
    Dir(#[from] DirError),
    #[error("File write failed: {0}")]
    Io(#[from] std::io::Error),
}

/// Cancellation tokens of running searches, keyed by the UI-generated search id.
#[derive(Default)]
pub struct SearchRegistry {
    tokens: DashMap<String, (u64, CancellationToken)>,
    next_gen: std::sync::atomic::AtomicU64,
}

impl SearchRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_with_gen(&self, search_id: &str) -> (u64, CancellationToken) {
        let gen_id = self
            .next_gen
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let token = CancellationToken::new();
        if let Some((_, previous)) = self
            .tokens
            .insert(search_id.to_string(), (gen_id, token.clone()))
        {
            previous.cancel();
        }
        (gen_id, token)
    }

    pub fn register(&self, search_id: &str) -> CancellationToken {
        self.register_with_gen(search_id).1
    }

    pub fn cancel(&self, search_id: &str) -> bool {
        match self.tokens.remove(search_id) {
            Some((_, (_, token))) => {
                token.cancel();
                true
            }
            None => false,
        }
    }

    pub fn finish_gen(&self, search_id: &str, gen_id: u64) {
        self.tokens.remove_if(search_id, |_, (g, _)| *g == gen_id);
    }

    pub fn finish(&self, search_id: &str) {
        self.tokens.remove(search_id);
    }
}

pub fn to_scope(scope: SearchScope) -> Scope {
    match scope {
        SearchScope::Base => Scope::Base,
        SearchScope::OneLevel => Scope::OneLevel,
        SearchScope::Subtree => Scope::Subtree,
    }
}

#[derive(Default)]
struct StreamOutcome {
    cancelled: bool,
    stopped: bool,
    server_truncated: bool,
}

struct StreamQuery<'q> {
    base: &'q str,
    scope: Scope,
    filter: &'q str,
    attrs: Vec<String>,
}

/// Shared streaming loop. `on_entry` returns `false` to stop early; the server operation is then abandoned.
async fn stream<F>(
    pool: &SessionPool,
    conn_id: &str,
    query: StreamQuery<'_>,
    token: Option<&CancellationToken>,
    mut on_entry: F,
) -> Result<StreamOutcome, DirError>
where
    F: FnMut(SearchEntry) -> bool,
{
    let mut session = pool.live_session(conn_id).await?;
    let page_size = session
        .profile
        .page_size
        .clamp(MIN_PAGE_SIZE, MAX_PAGE_SIZE);
    let paged = session.server.supports_paged_results;
    let ldap = &mut session.ldap;
    ldap.with_timeout(OP_TIMEOUT);
    let StreamQuery {
        base,
        scope,
        filter,
        attrs,
    } = query;
    let mut stream = if paged {
        ldap.streaming_search_with(PagedAdapter::new(page_size), base, scope, filter, attrs)
            .await?
    } else {
        ldap.streaming_search(base, scope, filter, attrs).await?
    };

    let mut outcome = StreamOutcome::default();
    loop {
        let next = match token {
            Some(t) => tokio::select! {
                biased;
                _ = t.cancelled() => {
                    outcome.cancelled = true;
                    break;
                }
                item = stream.next() => item?,
            },
            None => stream.next().await?,
        };
        let Some(item) = next else {
            break;
        };
        if item.is_ref() || item.is_intermediate() {
            continue;
        }
        if !on_entry(SearchEntry::construct(item)) {
            outcome.stopped = true;
            break;
        }
    }

    if outcome.cancelled || outcome.stopped {
        let msgid = stream.ldap_handle().last_id();
        let mut handle = stream.ldap_handle().clone();
        let _ = handle.abandon(msgid).await;
    }
    let result = stream.finish().await;
    if !(outcome.cancelled || outcome.stopped) {
        match result.rc {
            0 | 10 => {}
            3 | 4 | 11 => outcome.server_truncated = true,
            _ => return Err(DirError::Ldap(LdapError::from(result))),
        }
    }
    Ok(outcome)
}

fn to_hit(entry: SearchEntry, schema: &DirectorySchema) -> SearchHit {
    let dn = entry.dn.clone();
    let mut attributes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, values) in entry_values(entry, schema) {
        let lower = base_attr_name(&name).to_ascii_lowercase();
        let rendered: Vec<String> = values
            .into_iter()
            .map(|value| match value {
                RawValue::Text(text) => text,
                RawValue::Binary(bytes) => {
                    let decoded = match lower.as_str() {
                        "objectsid" => ad_codec::decode_windows_sid(&bytes),
                        "objectguid" => ad_codec::decode_windows_guid(&bytes),
                        _ => None,
                    };
                    decoded.unwrap_or_else(|| format!("base64:{}", B64.encode(&bytes)))
                }
            })
            .collect();
        attributes.entry(name).or_default().extend(rendered);
    }
    SearchHit { dn, attributes }
}

/// Runs a user search, emitting batches of hits. `emit` returns `false` when the receiver is gone.
pub async fn run_search<E>(
    pool: &SessionPool,
    conn_id: &str,
    request: SearchRequest,
    token: CancellationToken,
    mut emit: E,
) -> Result<SearchSummary, DirError>
where
    E: FnMut(SearchEvent) -> bool,
{
    let started = Instant::now();
    let filter = request.filter.trim().to_string();
    if filter.is_empty() {
        return Err(DirError::InvalidInput("A filter is required".into()));
    }
    let mut attrs: Vec<String> = request
        .attributes
        .iter()
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty())
        .collect();
    for a in &attrs {
        if !matches!(a.as_str(), "*" | "+" | "1.1") {
            validate_attribute_name(a)?;
        }
    }
    if attrs.is_empty() {
        attrs.push("*".into());
    }
    let max = request.max_results.clamp(1, MAX_SEARCH_RESULTS);
    let schema = pool.schema(conn_id)?;

    let mut batch: Vec<SearchHit> = Vec::with_capacity(BATCH_SIZE);
    let mut delivered = 0usize;
    let mut receiver_gone = false;
    let mut hit_limit = false;
    let query = StreamQuery {
        base: &request.base_dn,
        scope: to_scope(request.scope),
        filter: &filter,
        attrs,
    };
    let outcome = stream(pool, conn_id, query, Some(&token), |entry| {
        batch.push(to_hit(entry, &schema));
        delivered += 1;
        if batch.len() >= BATCH_SIZE
            && !emit(SearchEvent::Batch {
                hits: std::mem::take(&mut batch),
            })
        {
            receiver_gone = true;
            return false;
        }
        if delivered >= max {
            hit_limit = true;
            return false;
        }
        true
    })
    .await?;

    if !batch.is_empty() && !receiver_gone {
        emit(SearchEvent::Batch {
            hits: std::mem::take(&mut batch),
        });
    }
    let summary = SearchSummary {
        count: delivered,
        truncated: hit_limit || outcome.server_truncated,
        cancelled: outcome.cancelled || receiver_gone,
        elapsed_ms: started.elapsed().as_millis() as u64,
    };
    emit(SearchEvent::Done {
        summary: summary.clone(),
    });
    Ok(summary)
}

/// DNs in `base` (inclusive) for the given scope; fails if more than `cap` entries exist.
pub async fn collect_dns(
    pool: &SessionPool,
    conn_id: &str,
    base: &str,
    scope: Scope,
    cap: usize,
) -> Result<Vec<String>, DirError> {
    let mut dns = Vec::new();
    let query = StreamQuery {
        base,
        scope,
        filter: "(objectClass=*)",
        attrs: vec!["1.1".to_string()],
    };
    let outcome = stream(pool, conn_id, query, None, |entry| {
        dns.push(entry.dn);
        dns.len() <= cap
    })
    .await?;
    if outcome.stopped {
        return Err(DirError::InvalidInput(format!(
            "More than {cap} entries; narrow the operation"
        )));
    }
    if outcome.server_truncated {
        return Err(DirError::InvalidInput(
            "The server truncated the result (size or time limit); the entry list is incomplete"
                .into(),
        ));
    }
    Ok(dns)
}

fn exportable(values: Vec<(String, Vec<RawValue>)>, schema: &DirectorySchema) -> Vec<LdifAttr> {
    values
        .into_iter()
        .filter(|(name, _)| !is_protected(schema, name))
        .map(|(name, values)| LdifAttr { name, values })
        .collect()
}

/// Spool records by depth so parents are written before their children.
/// Separate temporary files keep the full export out of memory.
#[derive(Default)]
struct OrderedExport {
    by_depth: BTreeMap<usize, std::io::BufWriter<std::fs::File>>,
}

impl OrderedExport {
    fn push(&mut self, dn: &str, record: &str) -> std::io::Result<()> {
        let depth = crate::ldap::dn_depth(dn);
        let writer = match self.by_depth.entry(depth) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(std::io::BufWriter::new(tempfile::tempfile()?))
            }
        };
        writer.write_all(record.as_bytes())
    }

    fn write_to<W: Write>(self, out: &mut W) -> std::io::Result<()> {
        for (_, writer) in self.by_depth {
            let mut file = writer.into_inner().map_err(|err| err.into_error())?;
            file.rewind()?;
            std::io::copy(&mut file, out)?;
        }
        Ok(())
    }
}

/// Exports entries as LDIF content records, with parents before children.
pub async fn export_ldif<W: Write>(
    pool: &SessionPool,
    conn_id: &str,
    base: &str,
    scope: SearchScope,
    out: &mut W,
) -> Result<usize, ExportError> {
    let schema = pool.schema(conn_id)?;
    out.write_all(ldif::VERSION_HEADER.as_bytes())?;
    let mut ordered = OrderedExport::default();
    let mut written = 0usize;
    let mut deferred: Vec<String> = Vec::new();
    let mut io_error: Option<std::io::Error> = None;
    let query = StreamQuery {
        base,
        scope: to_scope(scope),
        filter: "(objectClass=*)",
        attrs: vec!["*".to_string()],
    };
    let outcome = stream(pool, conn_id, query, None, |entry| {
        let dn = entry.dn.clone();
        let values = entry_values(entry, &schema);
        if values
            .iter()
            .any(|(name, _)| parse_ad_range(name).1.is_some())
        {
            deferred.push(dn);
            return true;
        }
        let attrs = exportable(values, &schema);
        match ordered.push(&dn, &ldif::entry_to_ldif(&dn, &attrs)) {
            Ok(()) => {
                written += 1;
                true
            }
            Err(e) => {
                io_error = Some(e);
                false
            }
        }
    })
    .await?;
    if let Some(e) = io_error {
        return Err(e.into());
    }
    if outcome.server_truncated {
        return Err(DirError::InvalidInput(
            "The server truncated the export (size or time limit); the file is incomplete".into(),
        )
        .into());
    }
    for dn in deferred {
        let attrs: Vec<LdifAttr> = pool
            .get_entry(conn_id, &dn, false)
            .await?
            .into_iter()
            .filter(|a| !a.is_operational)
            .map(|a| LdifAttr {
                name: a.name,
                values: a.values.into_iter().map(|v| v.raw).collect(),
            })
            .collect();
        ordered.push(&dn, &ldif::entry_to_ldif(&dn, &attrs))?;
        written += 1;
    }
    ordered.write_to(out)?;
    out.flush()?;
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn export_orders_parents_before_children() {
        let mut ordered = OrderedExport::default();
        ordered
            .push("cn=child,ou=parent,dc=example", "child\n")
            .unwrap();
        ordered.push("ou=parent,dc=example", "parent\n").unwrap();
        ordered
            .push("cn=sibling,ou=parent,dc=example", "sibling\n")
            .unwrap();
        let mut output = Vec::new();
        ordered.write_to(&mut output).unwrap();
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "parent\nchild\nsibling\n"
        );
    }

    #[test]
    fn registry_cancels_and_replaces_tokens() {
        let registry = SearchRegistry::new();
        let first = registry.register("s1");
        assert!(!first.is_cancelled());
        assert!(registry.cancel("s1"));
        assert!(first.is_cancelled());
        assert!(!registry.cancel("s1"));
        let older = registry.register("s2");
        let newer = registry.register("s2");
        assert!(older.is_cancelled());
        assert!(!newer.is_cancelled());
        registry.finish("s2");
        assert!(!registry.cancel("s2"));
    }

    #[test]
    fn finish_gen_preserves_newer_replacement_token() {
        let registry = SearchRegistry::new();
        let (gen1, tok1) = registry.register_with_gen("s-race");
        let (gen2, tok2) = registry.register_with_gen("s-race");
        assert!(tok1.is_cancelled());
        assert!(!tok2.is_cancelled());
        registry.finish_gen("s-race", gen1);
        assert!(registry.cancel("s-race"));
        assert!(tok2.is_cancelled());
        registry.finish_gen("s-race", gen2);
    }

    #[test]
    fn hits_decode_binary_values() {
        let entry = SearchEntry {
            dn: "cn=x,dc=corp".into(),
            attrs: HashMap::from([("cn".to_string(), vec!["x".to_string()])]),
            bin_attrs: HashMap::from([
                (
                    "objectGUID".to_string(),
                    vec![vec![
                        0x33, 0x22, 0x11, 0x00, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99, 0xaa, 0xbb,
                        0xcc, 0xdd, 0xee, 0xff,
                    ]],
                ),
                ("jpegPhoto".to_string(), vec![vec![0xff, 0xd8]]),
            ]),
        };
        let hit = to_hit(entry, &DirectorySchema::default());
        assert_eq!(
            hit.attributes["objectGUID"],
            vec!["00112233-4455-6677-8899-aabbccddeeff"]
        );
        assert_eq!(hit.attributes["jpegPhoto"], vec!["base64:/9g="]);
        assert_eq!(hit.attributes["cn"], vec!["x"]);
    }

    #[test]
    fn scopes_map_to_ldap3() {
        assert_eq!(to_scope(SearchScope::Base), Scope::Base);
        assert_eq!(to_scope(SearchScope::OneLevel), Scope::OneLevel);
        assert_eq!(to_scope(SearchScope::Subtree), Scope::Subtree);
    }
}
