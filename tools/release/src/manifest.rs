//! The signed manifest: `latest.json` is `{"manifest": base64, "signature":
//! base64}`, the manifest `{"channel", "platforms": {<platform>: entry}}`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stash_crypto::DeviceIdentity;

use crate::Result;

pub const PLATFORMS: &[&str] = &["windows-x64", "linux-x64", "android", "macos"];
pub const CHANNELS: &[&str] = &["stable", "dev"];

pub fn parse_seed(seed: &str) -> Result<[u8; 32]> {
    BASE64
        .decode(seed.trim())
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| "the seed must be 32 bytes of base64".to_string())
}

pub fn parse_public_key(key: &str) -> Result<[u8; 32]> {
    BASE64
        .decode(key.trim())
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| "the public key must be 32 bytes of base64".to_string())
}

pub fn signing_key(seed: &[u8; 32]) -> DeviceIdentity {
    // Only the Ed25519 half signs; the X25519 half is unused.
    DeviceIdentity::from_secret_bytes(*seed, [0; 32])
}

pub fn public_key(seed: &[u8; 32]) -> String {
    BASE64.encode(signing_key(seed).ed25519_public_bytes())
}

/// Verifies a `latest.json` and returns its manifest.
pub fn open(envelope: &str, public: &[u8; 32]) -> Result<Value> {
    let envelope: Value = serde_json::from_str(envelope).map_err(|e| e.to_string())?;
    let field = |name: &str| -> Result<Vec<u8>> {
        envelope[name]
            .as_str()
            .and_then(|s| BASE64.decode(s).ok())
            .ok_or(format!("no base64 {name:?}"))
    };
    let manifest = field("manifest")?;
    let signature: [u8; 64] = field("signature")?
        .try_into()
        .map_err(|_| "the signature must be 64 bytes")?;
    stash_crypto::verify_signature(public, &manifest, &signature)
        .map_err(|_| "the signature doesn't match this key")?;
    serde_json::from_slice(&manifest).map_err(|e| e.to_string())
}

pub struct Entry<'a> {
    pub version: &'a str,
    pub build: u64,
    pub protocol: u32,
    pub notes: &'a str,
    pub url: &'a str,
    /// What it was built from, so a later publish can tell older code.
    pub commit: Option<&'a str>,
    /// Published builds with newer code than this one: apps on them don't
    /// take it for an update.
    pub older_than: &'a [u64],
    pub file: &'a [u8],
}

/// Puts `entry` into `existing` (a verified manifest, or none for a new
/// channel) as `platform`, and returns the signed `latest.json`.
pub fn update(
    existing: Option<Value>,
    channel: &str,
    platform: &str,
    entry: &Entry,
    seed: &[u8; 32],
) -> Result<String> {
    if !CHANNELS.contains(&channel) {
        return Err(format!("unknown channel {channel:?}, expected one of {CHANNELS:?}"));
    }
    if !PLATFORMS.contains(&platform) {
        return Err(format!("unknown platform {platform:?}, expected one of {PLATFORMS:?}"));
    }
    let mut manifest = existing.unwrap_or_else(|| json!({ "channel": channel, "platforms": {} }));
    if manifest["channel"] != channel {
        return Err(format!(
            "the manifest is for channel {}, not {channel:?}",
            manifest["channel"]
        ));
    }
    manifest["platforms"]
        .as_object_mut()
        .ok_or("the manifest has no platforms object")?
        .insert(
            platform.to_string(),
            json!({
                "version": entry.version,
                "build": entry.build,
                "protocol": entry.protocol,
                "date": today(),
                "notes": entry.notes,
                "url": entry.url,
                "commit": entry.commit,
                "older_than": entry.older_than,
                "sha256": hex(&Sha256::digest(entry.file)),
                "size": entry.file.len(),
            }),
        );
    let text = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let envelope = json!({
        "manifest": BASE64.encode(&text),
        "signature": BASE64.encode(signing_key(seed).sign(&text)),
    });
    Ok(envelope.to_string() + "\n")
}

/// The highest build any platform in a verified manifest has.
pub fn highest_build(manifest: &Value) -> u64 {
    manifest["platforms"]
        .as_object()
        .into_iter()
        .flat_map(|platforms| platforms.values())
        .filter_map(|entry| entry["build"].as_u64())
        .max()
        .unwrap_or(0)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Today's UTC date as YYYY-MM-DD.
fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (y, m, d) = civil_from_days((secs / 86_400) as i64);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Howard Hinnant's days-to-civil algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_517), (2026, 3, 5));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    }

    fn entry(build: u64) -> Entry<'static> {
        Entry {
            version: "0.3.0",
            build,
            protocol: 6,
            notes: "",
            url: "files/app.zip",
            commit: Some("0123abc"),
            older_than: &[],
            file: b"binary",
        }
    }

    #[test]
    fn records_the_commit_and_the_highest_build() {
        let (seed, _) = DeviceIdentity::generate().to_secret_bytes();
        let public = parse_public_key(&public_key(&seed)).unwrap();
        let first = update(None, "dev", "windows-x64", &entry(10), &seed).unwrap();
        let second = update(
            Some(open(&first, &public).unwrap()),
            "dev",
            "android",
            &entry(14),
            &seed,
        )
        .unwrap();
        let manifest = open(&second, &public).unwrap();
        assert_eq!(manifest["platforms"]["windows-x64"]["commit"], "0123abc");
        assert_eq!(highest_build(&manifest), 14);
    }

    #[test]
    fn updates_one_platform_and_keeps_the_others() {
        let (seed, _) = DeviceIdentity::generate().to_secret_bytes();
        let public = parse_public_key(&public_key(&seed)).unwrap();
        let first = update(None, "dev", "windows-x64", &entry(10), &seed).unwrap();
        let second = update(
            Some(open(&first, &public).unwrap()),
            "dev",
            "android",
            &entry(11),
            &seed,
        )
        .unwrap();
        let third = update(
            Some(open(&second, &public).unwrap()),
            "dev",
            "windows-x64",
            &entry(12),
            &seed,
        )
        .unwrap();

        let manifest = open(&third, &public).unwrap();
        assert_eq!(manifest["channel"], "dev");
        assert_eq!(manifest["platforms"]["windows-x64"]["build"], 12);
        assert_eq!(manifest["platforms"]["android"]["build"], 11);
        assert_eq!(
            manifest["platforms"]["android"]["sha256"],
            "9a3a45d01531a20e89ac6ae10b0b0beb0492acd7216a368aa062d1a5fecaf9cd"
        );

        let dev = open(&third, &public).unwrap();
        assert!(update(Some(dev), "stable", "android", &entry(13), &seed).is_err());
        let (other, _) = DeviceIdentity::generate().to_secret_bytes();
        assert!(open(&third, &parse_public_key(&public_key(&other)).unwrap()).is_err());
    }
}
