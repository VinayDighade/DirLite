//! Core performance regression tests for DirLite hot paths (zero extra dependencies).
//! Run with: `cargo test --test perf_core` (or `--release` for optimized timings).

use dirlite_lib::ad_codec::{decode_ad_filetime, decode_windows_guid, decode_windows_sid};
use dirlite_lib::import;
use dirlite_lib::ldap::normalize_dn;
use dirlite_lib::ldif::{self, LdifRecord};
use dirlite_lib::models::{AttrMod, AttrModOp, LdifAttr, RawValue};
use dirlite_lib::schema::DirectorySchema;
use std::collections::HashMap;
use std::time::{Duration, Instant};

fn budget(debug_ms: u64, release_ms: u64) -> Duration {
    if cfg!(debug_assertions) {
        Duration::from_millis(debug_ms)
    } else {
        Duration::from_millis(release_ms)
    }
}

#[test]
fn perf_ldif_roundtrip_5000_member_group() {
    let members: Vec<RawValue> = (0..5_000)
        .map(|i| RawValue::Text(format!("cn=user{i:05},ou=Bulk,dc=corp,dc=local")))
        .collect();
    let attrs = vec![
        LdifAttr {
            name: "objectClass".into(),
            values: vec![RawValue::Text("groupOfNames".into())],
        },
        LdifAttr {
            name: "cn".into(),
            values: vec![RawValue::Text("BigGroup".into())],
        },
        LdifAttr {
            name: "member".into(),
            values: members,
        },
    ];

    let t_write = Instant::now();
    let text = ldif::entry_to_ldif("cn=BigGroup,ou=Groups,dc=corp,dc=local", &attrs);
    let write_elapsed = t_write.elapsed();

    let t_parse = Instant::now();
    let records = ldif::parse(&text).expect("parse 5k-member group LDIF");
    let parse_elapsed = t_parse.elapsed();

    assert_eq!(records.len(), 1);
    match &records[0] {
        LdifRecord::Content { attrs: parsed, .. } => {
            let member = parsed
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case("member"))
                .expect("member attr present");
            assert_eq!(member.values.len(), 5_000);
        }
        other => panic!("unexpected record: {other:?}"),
    }

    let write_limit = budget(500, 100);
    let parse_limit = budget(1_000, 150);
    assert!(
        write_elapsed < write_limit,
        "LDIF write took {write_elapsed:?}, budget {write_limit:?}"
    );
    assert!(
        parse_elapsed < parse_limit,
        "LDIF parse took {parse_elapsed:?}, budget {parse_limit:?}"
    );
}

#[test]
fn perf_schema_parse_and_resolve_ad_scale() {
    let attr_defs: Vec<String> = (0..1_500)
        .map(|i| {
            format!(
                "( 1.2.840.113556.1.4.{i} NAME 'extAttr{i}' DESC 'Synthetic AD attribute {i}' SYNTAX 1.3.6.1.4.1.1466.115.121.1.15 SINGLE-VALUE )"
            )
        })
        .collect();

    let mut class_defs = Vec::with_capacity(200);
    class_defs.push(
        "( 2.5.6.0 NAME 'top' ABSTRACT MUST objectClass MAY ( extAttr0 $ extAttr1 ) )".to_string(),
    );
    for i in 1..200 {
        let sup = if i == 1 {
            "top".to_string()
        } else {
            format!("synthClass{}", i - 1)
        };
        let a = (i * 3) % 1_500;
        let b = (i * 3 + 1) % 1_500;
        let c = (i * 3 + 2) % 1_500;
        class_defs.push(format!(
            "( 1.2.840.113556.1.5.{i} NAME 'synthClass{i}' SUP {sup} STRUCTURAL MUST extAttr{a} MAY ( extAttr{b} $ extAttr{c} ) )"
        ));
    }

    let t_ingest = Instant::now();
    let schema = DirectorySchema::from_subschema(&class_defs, &attr_defs);
    let ingest_elapsed = t_ingest.elapsed();

    let t_resolve = Instant::now();
    let resolved = schema.resolve_effective_attributes(&["synthClass199".to_string()]);
    let resolve_elapsed = t_resolve.elapsed();

    assert!(resolved.must_attributes.len() >= 199);
    assert!(resolved.may_attributes.len() >= 300);

    let ingest_limit = budget(500, 100);
    let resolve_limit = budget(200, 50);
    assert!(
        ingest_elapsed < ingest_limit,
        "schema ingest took {ingest_elapsed:?}, budget {ingest_limit:?}"
    );
    assert!(
        resolve_elapsed < resolve_limit,
        "schema resolve took {resolve_elapsed:?}, budget {resolve_limit:?}"
    );
}

#[test]
fn perf_import_planner_1000_records() {
    let mut existing = HashMap::new();
    let mut records = Vec::with_capacity(1_000);
    for i in 0..1_000 {
        let dn = format!("cn=user{i:04},ou=People,dc=corp,dc=local");
        if i % 2 == 0 {
            existing.insert(
                normalize_dn(&dn),
                Some(vec![
                    LdifAttr {
                        name: "objectClass".into(),
                        values: vec![RawValue::Text("inetOrgPerson".into())],
                    },
                    LdifAttr {
                        name: "cn".into(),
                        values: vec![RawValue::Text(format!("user{i:04}"))],
                    },
                ]),
            );
            records.push(LdifRecord::Modify {
                dn,
                mods: vec![AttrMod {
                    op: AttrModOp::Replace,
                    name: "mail".into(),
                    values: vec![RawValue::Text(format!("user{i:04}@corp.local"))],
                }],
            });
        } else {
            existing.insert(normalize_dn(&dn), None);
            records.push(LdifRecord::Add {
                dn,
                attrs: vec![
                    LdifAttr {
                        name: "objectClass".into(),
                        values: vec![RawValue::Text("inetOrgPerson".into())],
                    },
                    LdifAttr {
                        name: "cn".into(),
                        values: vec![RawValue::Text(format!("user{i:04}"))],
                    },
                    LdifAttr {
                        name: "sn".into(),
                        values: vec![RawValue::Text("Perf".into())],
                    },
                ],
            });
        }
    }

    let protected = |name: &str| name.eq_ignore_ascii_case("createTimestamp");
    let t_plan = Instant::now();
    let planned = import::plan(records, &existing, &protected);
    let plan_elapsed = t_plan.elapsed();

    assert_eq!(planned.len(), 1_000);
    assert!(planned.iter().all(|p| p.view.conflict.is_none()));

    let plan_limit = budget(1_500, 250);
    assert!(
        plan_elapsed < plan_limit,
        "import plan (1000 records) took {plan_elapsed:?}, budget {plan_limit:?}"
    );
}

#[test]
fn perf_ad_decoders_10k_each() {
    let sid_bytes = [
        1u8, 5, 0, 0, 0, 0, 0, 5, 21, 0, 0, 0, 0x17, 0xbe, 0xfa, 0xd7, 0x3c, 0x5c, 0x51, 0xc8,
        0xe4, 0x15, 0xce, 0x01, 0xf4, 0x01, 0x00, 0x00,
    ];
    let guid_bytes = [
        0x33, 0x22, 0x11, 0x00, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
        0xff,
    ];
    let filetime: i64 = 134_080_000_000_000_000;

    let start = Instant::now();
    for _ in 0..10_000 {
        assert!(decode_windows_sid(&sid_bytes).is_some());
        assert!(decode_windows_guid(&guid_bytes).is_some());
        assert!(!decode_ad_filetime(filetime).is_empty());
    }
    let elapsed = start.elapsed();

    let limit = budget(1_000, 150);
    assert!(
        elapsed < limit,
        "10k AD decoder iterations took {elapsed:?}, budget {limit:?}"
    );
}
