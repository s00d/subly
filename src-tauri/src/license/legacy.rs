#![cfg_attr(not(all(store_iap, target_os = "macos")), allow(dead_code))]

//! Buyers of the paid app (before 1.1.0) keep Pro forever. The store tells which app version
//! the user first got: iOS `AppTransaction.originalAppVersion` (CFBundleVersion, a build number),
//! macOS App Store receipt attribute 19 (CFBundleShortVersionString). Android has no such API:
//! data left by an earlier version is the marker (see `License::seed_legacy_from_prior_data`).

/// First build of the free app: iOS reports build numbers.
const FIRST_FREE_BUILD: u64 = 10012;
/// First version of the free app: macOS reports marketing versions.
const FIRST_FREE_VERSION: [u64; 3] = [1, 1, 0];

/// `Some(true)` when the original version is a paid one; `None` when it cannot be read.
pub fn is_legacy_version(original: &str) -> Option<bool> {
    let v = original.trim();
    if let Ok(build) = v.parse::<u64>() {
        return Some(build < FIRST_FREE_BUILD);
    }
    let mut parts = [0u64; 3];
    for (i, p) in v.split('.').enumerate() {
        if i >= 3 {
            break;
        }
        parts[i] = p.parse().ok()?;
    }
    Some(parts < FIRST_FREE_VERSION)
}

/// Answer of the platform check: `Ok(Some(_))` final, `Ok(None)` no check on this platform,
/// `Err` try again later (offline, receipt missing).
#[cfg(store_iap)]
pub async fn probe() -> crate::errors::AppResult<Option<bool>> {
    #[cfg(target_os = "ios")]
    {
        let v = tauri::async_runtime::spawn_blocking(ios::original_app_version)
            .await
            .map_err(|e| crate::errors::AppError::Message(e.to_string()))?;
        return match v.as_deref() {
            // TestFlight / App Review: let testers buy.
            Some("sandbox") => Ok(Some(false)),
            Some(v) => is_legacy_version(v).map(Some).ok_or_else(|| format!("bad original version {v}").into()),
            None => Err("app transaction unavailable".into()),
        };
    }
    #[cfg(target_os = "macos")]
    {
        let path = std::env::current_exe()?
            .parent()
            .and_then(|p| p.parent())
            .map(|contents| contents.join("_MASReceipt/receipt"))
            .ok_or("no bundle")?;
        let raw = std::fs::read(&path)?;
        if receipt_attr(&raw, ATTR_ENVIRONMENT).is_some_and(|env| env != "Production") {
            return Ok(Some(false));
        }
        let v = receipt_attr(&raw, ATTR_ORIGINAL_VERSION).ok_or("no original version in receipt")?;
        return is_legacy_version(&v).map(Some).ok_or_else(|| format!("bad original version {v}").into());
    }
    #[allow(unreachable_code)]
    Ok(None)
}

#[cfg(all(store_iap, target_os = "ios"))]
mod ios {
    /// Calls `subly_original_app_version` from `ios-apple/widget_reload.swift`. Blocks: not on the main thread.
    pub fn original_app_version() -> Option<String> {
        unsafe {
            let sym = libc::dlsym(libc::RTLD_DEFAULT, c"subly_original_app_version".as_ptr());
            if sym.is_null() {
                return None;
            }
            let f: extern "C" fn() -> *mut libc::c_char = std::mem::transmute(sym);
            let p = f();
            if p.is_null() {
                return None;
            }
            let s = std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned();
            libc::free(p.cast());
            Some(s)
        }
    }
}

/// Receipt attribute types (Apple "Receipt Fields"; 0 is the undocumented environment).
pub const ATTR_ENVIRONMENT: i64 = 0;
pub const ATTR_ORIGINAL_VERSION: i64 = 19;

/// String value of a top-level receipt attribute. The receipt is PKCS#7 (DER, newer ones BER with
/// indefinite lengths); attributes are `SEQUENCE { INTEGER type, INTEGER version, OCTET STRING value }`.
/// No signature check: a forged receipt only unlocks this one user's own copy.
pub fn receipt_attr(raw: &[u8], ty: i64) -> Option<String> {
    search(raw, ty)
}

struct Tlv<'a> {
    tag: u8,
    body: &'a [u8],
    children: Option<Vec<Tlv<'a>>>,
}

fn parse_one(b: &[u8], depth: u8) -> Option<(Tlv<'_>, &[u8])> {
    if depth > 24 || b.len() < 2 || b[0] & 0x1f == 0x1f {
        return None;
    }
    let tag = b[0];
    let constructed = tag & 0x20 != 0;
    let (len, hdr) = match b[1] {
        l if l < 0x80 => (Some(l as usize), 2),
        0x80 => (None, 2),
        l => {
            let n = (l & 0x7f) as usize;
            if n > 4 || b.len() < 2 + n {
                return None;
            }
            (Some(b[2..2 + n].iter().fold(0usize, |a, &x| a << 8 | x as usize)), 2 + n)
        }
    };
    let rest = &b[hdr..];
    match len {
        Some(len) => {
            let body = rest.get(..len)?;
            let children = if constructed { Some(parse_all(body, depth + 1)?) } else { None };
            Some((Tlv { tag, body, children }, &rest[len..]))
        }
        None if constructed => {
            let mut kids = Vec::new();
            let mut cur = rest;
            loop {
                if cur.starts_with(&[0, 0]) {
                    return Some((Tlv { tag, body: &[], children: Some(kids) }, &cur[2..]));
                }
                let (k, r) = parse_one(cur, depth + 1)?;
                kids.push(k);
                cur = r;
            }
        }
        None => None,
    }
}

fn parse_all(mut b: &[u8], depth: u8) -> Option<Vec<Tlv<'_>>> {
    let mut out = Vec::new();
    while !b.is_empty() {
        let (t, r) = parse_one(b, depth)?;
        out.push(t);
        b = r;
    }
    Some(out)
}

fn int(b: &[u8]) -> Option<i64> {
    (!b.is_empty() && b.len() <= 8).then(|| b.iter().fold(if b[0] & 0x80 != 0 { -1i64 } else { 0 }, |a, &x| a << 8 | x as i64))
}

fn search(b: &[u8], ty: i64) -> Option<String> {
    find(&parse_all(b, 0)?, ty)
}

fn find(nodes: &[Tlv<'_>], ty: i64) -> Option<String> {
    for n in nodes {
        match &n.children {
            Some(k) => {
                if n.tag == 0x30
                    && k.len() == 3
                    && (k[0].tag, k[1].tag, k[2].tag) == (0x02, 0x02, 0x04)
                    && int(k[0].body) == Some(ty)
                {
                    if let Some((v, _)) = parse_one(k[2].body, 0).filter(|(v, _)| matches!(v.tag, 0x0c | 0x16)) {
                        return Some(String::from_utf8_lossy(v.body).into_owned());
                    }
                }
                if let Some(s) = find(k, ty) {
                    return Some(s);
                }
                // BER constructed OCTET STRING: the payload is split into chunks.
                if n.tag == 0x24 {
                    let joined: Vec<u8> = k.iter().flat_map(|c| c.body.iter().copied()).collect();
                    if let Some(s) = search(&joined, ty) {
                        return Some(s);
                    }
                }
            }
            // The signed payload is an OCTET STRING holding the attribute SET.
            None if n.tag == 0x04 => {
                if let Some(s) = search(n.body, ty) {
                    return Some(s);
                }
            }
            None => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn der(tag: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        if body.len() < 0x80 {
            out.push(body.len() as u8);
        } else {
            out.extend([0x82, (body.len() >> 8) as u8, body.len() as u8]);
        }
        out.extend_from_slice(body);
        out
    }

    fn ber_indef(tag: u8, parts: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![tag, 0x80];
        parts.iter().for_each(|p| out.extend(p));
        out.extend([0, 0]);
        out
    }

    fn attr(ty: u8, value: &str) -> Vec<u8> {
        let body = [der(0x02, &[ty]), der(0x02, &[1]), der(0x04, &der(0x0c, value.as_bytes()))].concat();
        der(0x30, &body)
    }

    fn payload(env: &str, version: &str) -> Vec<u8> {
        der(0x31, &[attr(0, env), attr(2, "com.s00d.subly"), attr(19, version)].concat())
    }

    const OID_DATA: &[u8] = &[0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x01];

    fn pkcs7_der(payload: &[u8]) -> Vec<u8> {
        let encap = der(0x30, &[OID_DATA.to_vec(), der(0xa0, &der(0x04, payload))].concat());
        let signed = der(0x30, &[der(0x02, &[1]), der(0x31, &[]), encap].concat());
        der(0x30, &[OID_DATA.to_vec(), der(0xa0, &signed)].concat())
    }

    fn pkcs7_ber(payload: &[u8]) -> Vec<u8> {
        let (a, b) = payload.split_at(payload.len() / 2);
        let chunks = ber_indef(0x24, &[der(0x04, a), der(0x04, b)]);
        let encap = ber_indef(0x30, &[OID_DATA.to_vec(), ber_indef(0xa0, &[chunks])]);
        let signed = ber_indef(0x30, &[der(0x02, &[1]), der(0x31, &[]), encap]);
        ber_indef(0x30, &[OID_DATA.to_vec(), ber_indef(0xa0, &[signed])])
    }

    #[test]
    fn versions() {
        assert_eq!(is_legacy_version("10011"), Some(true));
        assert_eq!(is_legacy_version("10012"), Some(false));
        assert_eq!(is_legacy_version("1.0.9"), Some(true));
        assert_eq!(is_legacy_version("1.0"), Some(true));
        assert_eq!(is_legacy_version("1.1.0"), Some(false));
        assert_eq!(is_legacy_version("1.10"), Some(false));
        assert_eq!(is_legacy_version("2"), Some(true), "bare number is a build");
        assert_eq!(is_legacy_version("beta"), None);
    }

    #[test]
    fn receipt_der_and_ber() {
        for raw in [pkcs7_der(&payload("Production", "1.0.9")), pkcs7_ber(&payload("Production", "1.0.9"))] {
            assert_eq!(receipt_attr(&raw, ATTR_ORIGINAL_VERSION).as_deref(), Some("1.0.9"));
            assert_eq!(receipt_attr(&raw, ATTR_ENVIRONMENT).as_deref(), Some("Production"));
            assert_eq!(receipt_attr(&raw, 99), None);
        }
        let sandbox = pkcs7_der(&payload("ProductionSandbox", "1.0"));
        assert_eq!(receipt_attr(&sandbox, ATTR_ENVIRONMENT).as_deref(), Some("ProductionSandbox"));
    }

    #[test]
    fn receipt_garbage() {
        assert_eq!(receipt_attr(&[], ATTR_ORIGINAL_VERSION), None);
        assert_eq!(receipt_attr(&[0x30, 0x80, 0x30], ATTR_ORIGINAL_VERSION), None);
        assert_eq!(receipt_attr(&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff], ATTR_ORIGINAL_VERSION), None);
    }
}
