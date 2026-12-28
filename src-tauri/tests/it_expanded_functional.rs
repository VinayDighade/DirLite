mod common;

use common::*;
use dirlite_lib::ldap::SessionPool;
use dirlite_lib::models::{AttrMod, AttrModOp, LdifAttr, RawValue};
use std::collections::HashSet;
use uuid::Uuid;

fn text(value: &str) -> RawValue {
    RawValue::Text(value.into())
}

fn class(name: &str) -> Vec<LdifAttr> {
    vec![LdifAttr {
        name: "objectClass".into(),
        values: vec![text(name)],
    }]
}

async fn fixture(id: &str) -> (SessionPool, String) {
    let (pool, _) = connect(openldap_profile(id, false)).await;
    let root = format!("ou=it-{},{}", Uuid::new_v4(), BASE_DN);
    pool.create_entry(id, &root, class("organizationalUnit"))
        .await
        .expect("create isolated fixture");
    (pool, root)
}

async fn remove(pool: &SessionPool, id: &str, dns: &[String]) {
    for dn in dns {
        pool.delete_single(id, dn)
            .await
            .expect("remove fixture entry");
    }
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn simultaneous_connections_keep_distinct_roots() {
    let pool = SessionPool::new();
    let first = pool
        .connect(openldap_profile("multi-corp", true), Some(PASSWORD.into()))
        .await
        .expect("connect corp");
    let second = pool
        .connect(
            profile("multi-mega", 22389, "cn=admin,dc=megacorp,dc=example", true),
            Some(PASSWORD.into()),
        )
        .await
        .expect("connect megacorp");
    assert!(first.roots.iter().any(|r| r.eq_ignore_ascii_case(BASE_DN)));
    let mega = "dc=megacorp,dc=example";
    assert!(second.roots.iter().any(|r| r.eq_ignore_ascii_case(mega)));
    pool.fetch_children("multi-corp", BASE_DN, None)
        .await
        .unwrap();
    pool.fetch_children("multi-mega", mega, None).await.unwrap();
    pool.disconnect("multi-corp").await;
    pool.fetch_children("multi-mega", mega, None).await.unwrap();
    pool.disconnect("multi-mega").await;
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn unicode_attribute_values_roundtrip() {
    let id = "it-unicode";
    let (pool, root) = fixture(id).await;
    let dn = format!("cn=unicode,{root}");
    let values = ["नमस्ते", "東京", "مرحبا", "café"];
    let mut attrs = class("inetOrgPerson");
    attrs.push(LdifAttr {
        name: "sn".into(),
        values: vec![text("Unicode")],
    });
    attrs.push(LdifAttr {
        name: "description".into(),
        values: values.iter().map(|v| text(v)).collect(),
    });
    pool.create_entry(id, &dn, attrs)
        .await
        .expect("create person");
    let entry = pool.get_entry(id, &dn, false).await.expect("read person");
    let actual: HashSet<_> = entry
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("description"))
        .unwrap()
        .values
        .iter()
        .map(|v| v.raw.clone())
        .filter_map(|v| match v {
            RawValue::Text(s) => Some(s),
            _ => None,
        })
        .collect();
    assert_eq!(actual, values.iter().map(|v| v.to_string()).collect());
    remove(&pool, id, &[dn, root]).await;
}

async fn count_children(pool: &SessionPool, id: &str, root: &str) -> usize {
    let mut cookie = None;
    let mut seen = HashSet::new();
    for _ in 0..5 {
        let page = pool.fetch_children(id, root, cookie).await.expect("page");
        assert!(!page.size_limit_exceeded);
        for node in page.nodes {
            assert!(seen.insert(node.dn), "duplicate entry across pages");
        }
        if !page.has_more {
            return seen.len();
        }
        cookie = Some(page.next_cookie.expect("continuation cookie"));
    }
    panic!("paging did not finish");
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn paging_handles_empty_and_page_size_boundaries() {
    let id = "it-page-boundaries";
    let mut profile = openldap_profile(id, false);
    profile.page_size = 50;
    let (pool, _) = connect(profile).await;
    let root = format!("ou=it-{},{}", Uuid::new_v4(), BASE_DN);
    pool.create_entry(id, &root, class("organizationalUnit"))
        .await
        .unwrap();
    assert_eq!(count_children(&pool, id, &root).await, 0);
    let mut children = Vec::new();
    for i in 0..51 {
        let dn = format!("ou=child{i:02},{root}");
        pool.create_entry(id, &dn, class("organizationalUnit"))
            .await
            .unwrap();
        children.push(dn);
        if [1, 49, 50, 51].contains(&children.len()) {
            assert_eq!(count_children(&pool, id, &root).await, children.len());
        }
    }
    children.reverse();
    children.push(root);
    remove(&pool, id, &children).await;
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn editing_one_multivalue_preserves_the_others() {
    let id = "it-multivalue";
    let (pool, root) = fixture(id).await;
    let dn = format!("cn=values,{root}");
    let mut attrs = class("inetOrgPerson");
    attrs.push(LdifAttr {
        name: "sn".into(),
        values: vec![text("Values")],
    });
    attrs.push(LdifAttr {
        name: "description".into(),
        values: vec![text("first"), text("second")],
    });
    pool.create_entry(id, &dn, attrs).await.unwrap();
    for (op, value) in [(AttrModOp::Add, "third"), (AttrModOp::Delete, "second")] {
        pool.modify_entry(
            id,
            &dn,
            vec![AttrMod {
                op,
                name: "description".into(),
                values: vec![text(value)],
            }],
        )
        .await
        .unwrap();
    }
    let entry = pool.get_entry(id, &dn, false).await.unwrap();
    let values: HashSet<_> = entry
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("description"))
        .unwrap()
        .values
        .iter()
        .filter_map(|v| match &v.raw {
            RawValue::Text(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(values, HashSet::from(["first".into(), "third".into()]));
    remove(&pool, id, &[dn, root]).await;
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn renaming_subtree_preserves_descendants() {
    let id = "it-rename-tree";
    let (pool, root) = fixture(id).await;
    let child = format!("ou=child,{root}");
    let leaf = format!("cn=leaf,{child}");
    pool.create_entry(id, &child, class("organizationalUnit"))
        .await
        .unwrap();
    let mut attrs = class("inetOrgPerson");
    attrs.push(LdifAttr {
        name: "sn".into(),
        values: vec![text("Leaf")],
    });
    pool.create_entry(id, &leaf, attrs).await.unwrap();
    let new_rdn = format!("ou=renamed-{}", Uuid::new_v4());
    let renamed = pool
        .rename_entry(id, &root, &new_rdn, true, None)
        .await
        .unwrap();
    let new_child = format!("ou=child,{renamed}");
    let new_leaf = format!("cn=leaf,{new_child}");
    assert!(pool.read_snapshot(id, &root).await.unwrap().is_none());
    assert!(pool.read_snapshot(id, &new_leaf).await.unwrap().is_some());
    remove(&pool, id, &[new_leaf, new_child, renamed]).await;
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn moving_subtree_preserves_descendants() {
    let id = "it-move-tree";
    let (pool, root) = fixture(id).await;
    let source = format!("ou=source,{root}");
    let destination = format!("ou=destination,{root}");
    let leaf = format!("cn=leaf,{source}");
    for dn in [&source, &destination] {
        pool.create_entry(id, dn, class("organizationalUnit"))
            .await
            .unwrap();
    }
    let mut attrs = class("inetOrgPerson");
    attrs.push(LdifAttr {
        name: "sn".into(),
        values: vec![text("Leaf")],
    });
    pool.create_entry(id, &leaf, attrs).await.unwrap();
    let moved = pool
        .rename_entry(id, &source, "ou=source", true, Some(&destination))
        .await
        .unwrap();
    let moved_leaf = format!("cn=leaf,{moved}");
    assert!(pool.read_snapshot(id, &source).await.unwrap().is_none());
    assert!(pool.read_snapshot(id, &moved_leaf).await.unwrap().is_some());
    remove(&pool, id, &[moved_leaf, moved, destination, root]).await;
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn concurrent_searches_keep_results_separate() {
    use dirlite_lib::models::{SearchEvent, SearchRequest, SearchScope};
    use dirlite_lib::search;
    use tokio_util::sync::CancellationToken;

    let pool = SessionPool::new();
    for id in ["search-one", "search-two"] {
        pool.connect(openldap_profile(id, true), Some(PASSWORD.into()))
            .await
            .unwrap();
    }
    async fn search_base(pool: &SessionPool, id: &str, base: &str) -> Vec<String> {
        let mut hits = Vec::new();
        let summary = search::run_search(
            pool,
            id,
            SearchRequest {
                base_dn: base.into(),
                scope: SearchScope::Base,
                filter: "(objectClass=*)".into(),
                attributes: vec!["ou".into()],
                max_results: 10,
            },
            CancellationToken::new(),
            |event| {
                if let SearchEvent::Batch { hits: batch } = event {
                    hits.extend(batch.into_iter().map(|hit| hit.dn));
                }
                true
            },
        )
        .await
        .unwrap();
        assert_eq!(summary.count, hits.len());
        hits
    }
    let (people, groups) = tokio::join!(
        search_base(&pool, "search-one", PEOPLE_DN),
        search_base(&pool, "search-two", GROUPS_DN)
    );
    assert_eq!(people.len(), 1);
    assert_eq!(groups.len(), 1);
    assert!(people[0].eq_ignore_ascii_case(PEOPLE_DN));
    assert!(groups[0].eq_ignore_ascii_case(GROUPS_DN));
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn empty_subtree_search_returns_no_results() {
    use dirlite_lib::models::{SearchRequest, SearchScope};
    use dirlite_lib::search;
    use tokio_util::sync::CancellationToken;

    let id = "it-empty-search";
    let (pool, root) = fixture(id).await;
    let summary = search::run_search(
        &pool,
        id,
        SearchRequest {
            base_dn: root.clone(),
            scope: SearchScope::OneLevel,
            filter: "(objectClass=*)".into(),
            attributes: vec![],
            max_results: 100,
        },
        CancellationToken::new(),
        |_| true,
    )
    .await
    .unwrap();
    assert_eq!(summary.count, 0);
    assert!(!summary.truncated);
    remove(&pool, id, &[root]).await;
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn exported_unicode_records_roundtrip_as_ldif() {
    use dirlite_lib::models::SearchScope;
    use dirlite_lib::{ldif, search};

    let id = "it-ldif-multi";
    let (pool, root) = fixture(id).await;
    let mut children = Vec::new();
    for (i, value) in ["東京", "café", "line one\nline two"].iter().enumerate() {
        let dn = format!("cn=record{i},{root}");
        let mut attrs = class("inetOrgPerson");
        attrs.push(LdifAttr {
            name: "sn".into(),
            values: vec![text("Record")],
        });
        attrs.push(LdifAttr {
            name: "description".into(),
            values: vec![text(value)],
        });
        pool.create_entry(id, &dn, attrs).await.unwrap();
        children.push(dn);
    }
    let mut output = Vec::new();
    let count = search::export_ldif(&pool, id, &root, SearchScope::Subtree, &mut output)
        .await
        .unwrap();
    let records = ldif::parse(std::str::from_utf8(&output).unwrap()).unwrap();
    assert_eq!(count, 4);
    assert_eq!(records.len(), count);
    let mut serialized = String::new();
    for record in &records {
        ldif::write_record(&mut serialized, record);
    }
    assert_eq!(ldif::parse(&serialized).unwrap(), records);
    children.reverse();
    children.push(root);
    remove(&pool, id, &children).await;
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn large_export_contains_all_entries_across_pages() {
    use dirlite_lib::models::SearchScope;
    use dirlite_lib::{ldif, search};

    let id = "it-large-export";
    let (pool, root) = fixture(id).await;
    let mut children = Vec::new();
    for i in 0..1100 {
        let dn = format!("cn=item{i:04},{root}");
        let mut attrs = class("inetOrgPerson");
        attrs.push(LdifAttr {
            name: "sn".into(),
            values: vec![text("Item")],
        });
        pool.create_entry(id, &dn, attrs).await.unwrap();
        children.push(dn);
    }
    let mut output = Vec::new();
    let count = search::export_ldif(&pool, id, &root, SearchScope::Subtree, &mut output)
        .await
        .unwrap();
    let records = ldif::parse(std::str::from_utf8(&output).unwrap()).unwrap();
    assert_eq!(count, children.len() + 1);
    assert_eq!(records.len(), count);
    let exported: HashSet<_> = records
        .iter()
        .map(|record| record.dn().to_string())
        .collect();
    assert!(children.iter().all(|dn| exported.contains(dn)));
    children.push(root);
    remove(&pool, id, &children).await;
}
