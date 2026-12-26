use crate::models::{AttributeValue, LdapAttribute, RawValue};
use chrono::{NaiveDateTime, TimeZone, Utc};
use sha2::{Digest, Sha256};

/// Enriches raw LDAP attributes with human-readable Active Directory & LDAP decodings.
/// `RawValue` is never modified; only `display_text` and `decoded_hint` change.
pub fn enrich_attributes(attrs: &mut [LdapAttribute]) {
    for attr in attrs.iter_mut() {
        let lower_name = attr
            .name
            .split(';')
            .next()
            .unwrap_or(&attr.name)
            .to_ascii_lowercase();
        for val in attr.values.iter_mut() {
            decode_single_value(&lower_name, val);
        }
    }
}

fn decode_single_value(attr_lower: &str, val: &mut AttributeValue) {
    match (&val.raw, attr_lower) {
        (RawValue::Binary(bytes), "objectsid") => {
            if let Some(sid_str) = decode_windows_sid(bytes) {
                val.display_text = sid_str;
                val.decoded_hint = Some(format!(
                    "Windows Security Identifier ({} bytes)",
                    bytes.len()
                ));
            }
        }
        (RawValue::Binary(bytes), "objectguid") => {
            if let Some(guid_str) = decode_windows_guid(bytes) {
                val.display_text = guid_str;
                val.decoded_hint = Some("Active Directory Mixed-Endian GUID".into());
            }
        }
        (RawValue::Binary(bytes), "usercertificate" | "cacertificate" | "usersmimecertificate") => {
            val.display_text = format!("X.509 certificate ({} bytes)", bytes.len());
            let fingerprint = sha256_fingerprint(bytes);
            val.decoded_hint = Some(match decode_certificate_validity(bytes) {
                Some((not_before, not_after)) => {
                    let status = if Utc::now().naive_utc() > not_after {
                        "EXPIRED · "
                    } else {
                        ""
                    };
                    format!(
                        "{status}Valid {} → {} UTC · SHA-256 {fingerprint}",
                        not_before.format("%Y-%m-%d %H:%M:%S"),
                        not_after.format("%Y-%m-%d %H:%M:%S")
                    )
                }
                None => format!("Unparsed certificate · SHA-256 {fingerprint}"),
            });
        }
        (RawValue::Binary(bytes), "jpegphoto" | "thumbnailphoto") => {
            val.decoded_hint = Some(format!("JPEG image ({} bytes)", bytes.len()));
        }
        (RawValue::Text(txt), "useraccountcontrol" | "msds-user-account-control-computed") => {
            if let Ok(flags) = txt.parse::<u32>() {
                let names = decode_uac_flags(flags);
                val.decoded_hint = Some(if names.is_empty() {
                    format!("0x{:08X}", flags)
                } else {
                    format!("0x{:08X} · {}", flags, names.join(" | "))
                });
            }
        }
        (RawValue::Text(txt), "grouptype") => {
            if let Ok(gt) = txt.parse::<i32>() {
                val.decoded_hint = Some(decode_group_type(gt));
            }
        }
        (
            RawValue::Text(txt),
            "pwdlastset"
            | "lastlogontimestamp"
            | "lastlogon"
            | "lastlogoff"
            | "accountexpires"
            | "badpasswordtime"
            | "lockouttime"
            | "msds-userpasswordexpirytimecomputed",
        ) => {
            if let Ok(ticks) = txt.parse::<i64>() {
                val.decoded_hint = Some(decode_ad_filetime(ticks));
            }
        }
        (
            RawValue::Text(txt),
            "whencreated" | "whenchanged" | "createtimestamp" | "modifytimestamp",
        ) => {
            if let Some(human) = decode_generalized_time(txt) {
                val.decoded_hint = Some(human);
            }
        }
        _ => {}
    }
}

/// Decodes a binary Windows SID (`S-R-I-S1-S2-...`) per MS-DTYP 2.4.2.2.
pub fn decode_windows_sid(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 8 {
        return None;
    }
    let revision = bytes[0];
    let sub_auth_count = bytes[1] as usize;

    // MS-DTYP 2.4.2.2 specifies a maximum of 15 sub-authorities
    if sub_auth_count > 15 || bytes.len() != 8 + (sub_auth_count * 4) {
        return None;
    }

    // 48-bit big-endian IdentifierAuthority
    let mut authority: u64 = 0;
    for &b in &bytes[2..8] {
        authority = (authority << 8) | (b as u64);
    }

    let mut out = format!("S-{}-{}", revision, authority);
    for i in 0..sub_auth_count {
        let offset = 8 + i * 4;
        let sub_auth = u32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]);
        out.push_str(&format!("-{}", sub_auth));
    }

    Some(out)
}

/// Decodes a 16-byte Active Directory mixed-endian `objectGUID` into RFC 4122 text form.
pub fn decode_windows_guid(bytes: &[u8]) -> Option<String> {
    if bytes.len() != 16 {
        return None;
    }
    let d1 = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let d2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    let d3 = u16::from_le_bytes([bytes[6], bytes[7]]);

    Some(format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        d1,
        d2,
        d3,
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    ))
}

/// Converts Windows FILETIME (100-ns intervals since 1601-01-01) into UTC text, handling AD sentinels.
pub fn decode_ad_filetime(ticks: i64) -> String {
    if ticks <= 0 {
        return "Never / Not Set (0)".into();
    }
    // 0x7FFFFFFFFFFFFFFF is Active Directory's "Never Expires" sentinel
    if ticks == i64::MAX {
        return "Never Expires (Max Sentinel)".into();
    }

    const EPOCH_DIFF_SECONDS: i64 = 11_644_473_600;
    let total_secs = (ticks / 10_000_000) - EPOCH_DIFF_SECONDS;
    let nanos = ((ticks % 10_000_000) * 100) as u32;

    match Utc.timestamp_opt(total_secs, nanos).single() {
        Some(dt) => dt.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
        None => format!("Out-of-range FILETIME ({})", ticks),
    }
}

/// Parses RFC 4517 GeneralizedTime in UTC (e.g., `20261218174300.0Z` or `20261218174300Z`).
pub fn parse_generalized_time(raw: &str) -> Option<NaiveDateTime> {
    let trimmed = raw.trim().strip_suffix('Z')?;
    let base = trimmed.split(['.', ',']).next()?;
    NaiveDateTime::parse_from_str(base, "%Y%m%d%H%M%S").ok()
}

/// Formats RFC 4517 GeneralizedTime as `YYYY-MM-DD HH:MM:SS UTC`.
pub fn decode_generalized_time(raw: &str) -> Option<String> {
    parse_generalized_time(raw).map(|dt| dt.format("%Y-%m-%d %H:%M:%S UTC").to_string())
}

/// Decodes Active Directory `userAccountControl` bitmask flags.
pub fn decode_uac_flags(uac: u32) -> Vec<&'static str> {
    const FLAGS: &[(u32, &str)] = &[
        (0x0000_0001, "SCRIPT"),
        (0x0000_0002, "ACCOUNTDISABLE"),
        (0x0000_0008, "HOMEDIR_REQUIRED"),
        (0x0000_0010, "LOCKOUT"),
        (0x0000_0020, "PASSWD_NOTREQD"),
        (0x0000_0040, "PASSWD_CANT_CHANGE"),
        (0x0000_0080, "ENCRYPTED_TEXT_PWD_ALLOWED"),
        (0x0000_0200, "NORMAL_ACCOUNT"),
        (0x0000_0800, "INTERDOMAIN_TRUST_ACCOUNT"),
        (0x0000_1000, "WORKSTATION_TRUST_ACCOUNT"),
        (0x0000_2000, "SERVER_TRUST_ACCOUNT"),
        (0x0001_0000, "DONT_EXPIRE_PASSWORD"),
        (0x0004_0000, "SMARTCARD_REQUIRED"),
        (0x0008_0000, "TRUSTED_FOR_DELEGATION"),
        (0x0010_0000, "NOT_DELEGATED"),
        (0x0020_0000, "USE_DES_KEY_ONLY"),
        (0x0040_0000, "DONT_REQ_PREAUTH"),
        (0x0080_0000, "PASSWORD_EXPIRED"),
        (0x0100_0000, "TRUSTED_TO_AUTH_FOR_DELEGATION"),
        (0x0200_0000, "NO_AUTH_DATA_REQUIRED"),
        (0x0400_0000, "PARTIAL_SECRETS_ACCOUNT"),
    ];

    FLAGS
        .iter()
        .filter_map(|&(mask, label)| if (uac & mask) != 0 { Some(label) } else { None })
        .collect()
}

fn decode_group_type(gt: i32) -> String {
    let raw = gt as u32;
    let scope = if (raw & 0x0000_0002) != 0 {
        "Global"
    } else if (raw & 0x0000_0004) != 0 {
        "Domain Local"
    } else if (raw & 0x0000_0008) != 0 {
        "Universal"
    } else {
        "Built-in"
    };
    let kind = if (raw & 0x8000_0000) != 0 {
        "Security Group"
    } else {
        "Distribution Group"
    };
    format!("{} {}", scope, kind)
}

/// Uppercase, colon-separated SHA-256 fingerprint.
pub fn sha256_fingerprint(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Reads one DER TLV: returns (tag, content, remaining input).
fn der_read(input: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = input.split_first()?;
    let (&len0, rest) = rest.split_first()?;
    let (len, rest) = if len0 < 0x80 {
        (len0 as usize, rest)
    } else {
        let n = (len0 & 0x7F) as usize;
        if n == 0 || n > 4 || rest.len() < n {
            return None;
        }
        let mut len = 0usize;
        for &b in &rest[..n] {
            len = (len << 8) | b as usize;
        }
        (len, &rest[n..])
    };
    if rest.len() < len {
        return None;
    }
    Some((tag, &rest[..len], &rest[len..]))
}

fn der_time(tag: u8, bytes: &[u8]) -> Option<NaiveDateTime> {
    let text = std::str::from_utf8(bytes).ok()?;
    let full = match tag {
        // UTCTime: YYMMDDHHMMSSZ (RFC 5280: YY >= 50 means 19YY)
        0x17 => {
            let yy: u32 = text.get(0..2)?.parse().ok()?;
            format!("{}{}", if yy >= 50 { "19" } else { "20" }, text)
        }
        // GeneralizedTime: YYYYMMDDHHMMSSZ
        0x18 => text.to_string(),
        _ => return None,
    };
    parse_generalized_time(&full)
}

/// Extracts (notBefore, notAfter) from a DER-encoded X.509 certificate.
pub fn decode_certificate_validity(der: &[u8]) -> Option<(NaiveDateTime, NaiveDateTime)> {
    let (tag, certificate, _) = der_read(der)?;
    if tag != 0x30 {
        return None;
    }
    let (tag, tbs, _) = der_read(certificate)?;
    if tag != 0x30 {
        return None;
    }
    let mut cur = tbs;
    let (tag, _, rest) = der_read(cur)?;
    if tag == 0xA0 {
        cur = rest; // explicit [0] version
    }
    let (tag, _, rest) = der_read(cur)?; // serialNumber
    if tag != 0x02 {
        return None;
    }
    cur = rest;
    let (tag, _, rest) = der_read(cur)?; // signature AlgorithmIdentifier
    if tag != 0x30 {
        return None;
    }
    cur = rest;
    let (tag, _, rest) = der_read(cur)?; // issuer Name
    if tag != 0x30 {
        return None;
    }
    cur = rest;
    let (tag, validity, _) = der_read(cur)?;
    if tag != 0x30 {
        return None;
    }
    let (t1, not_before, rest) = der_read(validity)?;
    let (t2, not_after, _) = der_read(rest)?;
    Some((der_time(t1, not_before)?, der_time(t2, not_after)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        if content.len() < 0x80 {
            out.push(content.len() as u8);
        } else {
            out.push(0x82);
            out.push((content.len() >> 8) as u8);
            out.push(content.len() as u8);
        }
        out.extend_from_slice(content);
        out
    }

    fn sample_certificate() -> Vec<u8> {
        let validity = [tlv(0x17, b"250101000000Z"), tlv(0x18, b"20990101000000Z")].concat();
        let tbs = [
            tlv(0xA0, &tlv(0x02, &[0x02])),
            tlv(0x02, &[0x01]),
            tlv(0x30, &[]),
            tlv(0x30, &[0u8; 200]), // long-form length exercises the 0x82 path
            tlv(0x30, &validity),
        ]
        .concat();
        tlv(
            0x30,
            &[tlv(0x30, &tbs), tlv(0x30, &[]), tlv(0x03, &[0x00])].concat(),
        )
    }

    #[test]
    fn test_decode_domain_admin_sid() {
        // S-1-5-21-3623811015-3361044348-30300820-500
        let sid_bytes: Vec<u8> = vec![
            0x01, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, // Rev 1, 5 sub-auths, Authority 5
            0x15, 0x00, 0x00, 0x00, // 21
            0xc7, 0xf7, 0xfe, 0xd7, // 3623811015
            0x7c, 0x77, 0x55, 0xc8, // 3361044348
            0x94, 0x5a, 0xce, 0x01, // 30300820
            0xf4, 0x01, 0x00, 0x00, // 500 (Administrator RID)
        ];
        assert_eq!(
            decode_windows_sid(&sid_bytes).as_deref(),
            Some("S-1-5-21-3623811015-3361044348-30300820-500")
        );
    }

    #[test]
    fn test_decode_well_known_builtin_admins_sid() {
        let sid = [1u8, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 32, 2, 0, 0];
        assert_eq!(decode_windows_sid(&sid).as_deref(), Some("S-1-5-32-544"));
    }

    #[test]
    fn test_reject_invalid_or_oversized_sid() {
        assert_eq!(decode_windows_sid(&[0x01, 0x05, 0x00]), None);
        // 16 sub-authorities exceeds MS-DTYP max of 15
        let mut oversized = vec![0x01, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05];
        oversized.extend(vec![0u8; 16 * 4]);
        assert_eq!(decode_windows_sid(&oversized), None);
    }

    #[test]
    fn test_decode_mixed_endian_guid() {
        let raw_guid: [u8; 16] = [
            0x33, 0x22, 0x11, 0x00, // LE u32 -> 00112233
            0x55, 0x44, // LE u16 -> 4455
            0x77, 0x66, // LE u16 -> 6677
            0x88, 0x99, // BE -> 8899
            0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff, // BE -> aabbccddeeff
        ];
        assert_eq!(
            decode_windows_guid(&raw_guid).as_deref(),
            Some("00112233-4455-6677-8899-aabbccddeeff")
        );
        assert_eq!(decode_windows_guid(&raw_guid[..15]), None);
    }

    #[test]
    fn test_filetime_and_generalized_time() {
        assert_eq!(decode_ad_filetime(0), "Never / Not Set (0)");
        assert_eq!(
            decode_ad_filetime(9_223_372_036_854_775_807),
            "Never Expires (Max Sentinel)"
        );
        // 2026-01-01 00:00:00 UTC -> 134116992000000000
        assert_eq!(
            decode_ad_filetime(134_116_992_000_000_000),
            "2026-01-01 00:00:00 UTC"
        );
        assert_eq!(
            decode_generalized_time("20261218174300.0Z").as_deref(),
            Some("2026-12-18 17:43:00 UTC")
        );
        assert_eq!(
            decode_generalized_time("20261218174300Z").as_deref(),
            Some("2026-12-18 17:43:00 UTC")
        );
        assert_eq!(decode_generalized_time("20261218174300+0530"), None);
    }

    #[test]
    fn test_uac_flags() {
        // 514 = NORMAL_ACCOUNT (512) + ACCOUNTDISABLE (2)
        assert_eq!(
            decode_uac_flags(514),
            vec!["ACCOUNTDISABLE", "NORMAL_ACCOUNT"]
        );
    }

    #[test]
    fn test_group_type() {
        // -2147483646 = 0x80000002 (Global Security)
        assert_eq!(decode_group_type(-2_147_483_646), "Global Security Group");
        assert_eq!(decode_group_type(8), "Universal Distribution Group");
    }

    #[test]
    fn test_certificate_validity_and_fingerprint() {
        let cert = sample_certificate();
        let (nb, na) = decode_certificate_validity(&cert).expect("validity parsed");
        assert_eq!(nb.to_string(), "2025-01-01 00:00:00");
        assert_eq!(na.to_string(), "2099-01-01 00:00:00");
        assert_eq!(decode_certificate_validity(&cert[..cert.len() - 5]), None);
        assert_eq!(
            sha256_fingerprint(b""),
            "E3:B0:C4:42:98:FC:1C:14:9A:FB:F4:C8:99:6F:B9:24:27:AE:41:E4:64:9B:93:4C:A4:95:99:1B:78:52:B8:55"
        );
    }

    #[test]
    fn test_enrich_strips_attribute_options() {
        let mut attrs = vec![LdapAttribute {
            name: "userCertificate;binary".into(),
            values: vec![AttributeValue {
                raw: RawValue::Binary(sample_certificate()),
                display_text: String::new(),
                decoded_hint: None,
            }],
            is_operational: false,
            is_binary: true,
            is_readonly: true,
            must_contain: false,
        }];
        enrich_attributes(&mut attrs);
        let value = &attrs[0].values[0];
        assert!(value.display_text.starts_with("X.509 certificate ("));
        assert!(
            value
                .decoded_hint
                .as_deref()
                .unwrap()
                .contains("Valid 2025-01-01 00:00:00 → 2099-01-01 00:00:00 UTC")
        );
    }
}
