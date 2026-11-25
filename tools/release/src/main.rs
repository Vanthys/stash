//! Signs the update manifests the app checks (`<update url>/<channel>/latest.json`).
//!
//!   stash-release keygen
//!   stash-release add <latest.json> --channel <c> --platform <p> --file <path>
//!       --version <v> --build <n> --protocol <n> [--notes <file.md>] [--url <url>]
//!   stash-release show <latest.json> --key <public key>
//!
//! `add` creates or updates `latest.json` in place: it replaces one
//! platform's entry and signs the result with the seed in `STASH_RELEASE_KEY`.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stash_crypto::DeviceIdentity;

const PLATFORMS: &[&str] = &["windows-x64", "linux-x64", "android", "macos"];
const CHANNELS: &[&str] = &["stable", "dev"];
const KEY_VAR: &str = "STASH_RELEASE_KEY";

type Result<T> = std::result::Result<T, String>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("keygen") => keygen(),
        Some("add") => add(&args[1..]),
        Some("show") => show(&args[1..]),
        _ => Err("usage: stash-release keygen | add <latest.json> ... | show <latest.json> --key <key>".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("stash-release: {e}");
            ExitCode::FAILURE
        }
    }
}

fn keygen() -> Result<()> {
    let (seed, _) = DeviceIdentity::generate().to_secret_bytes();
    let key = signing_key(&seed);
    println!("public key (STASH_UPDATE_KEY in app/update.json):");
    println!("  {}", BASE64.encode(key.ed25519_public_bytes()));
    println!("secret seed ({KEY_VAR}, keep it secret and backed up):");
    println!("  {}", BASE64.encode(seed));
    Ok(())
}

fn add(args: &[String]) -> Result<()> {
    let (path, opts) = parse(args)?;
    let channel = opts.required("channel")?;
    let platform = opts.required("platform")?;
    if !CHANNELS.contains(&channel) {
        return Err(format!("unknown channel {channel:?}, expected one of {CHANNELS:?}"));
    }
    if !PLATFORMS.contains(&platform) {
        return Err(format!("unknown platform {platform:?}, expected one of {PLATFORMS:?}"));
    }
    let file = opts.required("file")?;
    let build: u64 = opts
        .required("build")?
        .parse()
        .map_err(|_| "--build must be a number")?;
    let protocol: u32 = opts
        .required("protocol")?
        .parse()
        .map_err(|_| "--protocol must be a number")?;
    let notes = match opts.get("notes") {
        Some(p) => std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?,
        None => String::new(),
    };
    let name = Path::new(file)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("--file has no file name")?;
    let url = opts.get("url").map_or_else(|| format!("files/{name}"), str::to_string);

    let seed = std::env::var(KEY_VAR).map_err(|_| format!("set {KEY_VAR} to the secret seed"))?;
    let seed: [u8; 32] = BASE64
        .decode(seed.trim())
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or(format!("{KEY_VAR} must be a base64 32-byte seed"))?;
    let key = signing_key(&seed);

    let mut manifest = if Path::new(path).exists() {
        let existing = open(path, &key.ed25519_public_bytes())?;
        if existing["channel"] != channel {
            return Err(format!(
                "{path} is for channel {}, not {channel:?}",
                existing["channel"]
            ));
        }
        existing
    } else {
        json!({ "channel": channel, "platforms": {} })
    };

    let version = opts.required("version")?;
    let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    let entry = json!({
        "version": version,
        "build": build,
        "protocol": protocol,
        "date": today(),
        "notes": notes,
        "url": url,
        "sha256": hex(&Sha256::digest(&bytes)),
        "size": bytes.len(),
    });
    manifest["platforms"]
        .as_object_mut()
        .ok_or("manifest has no platforms object")?
        .insert(platform.to_string(), entry);

    let text = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let envelope = json!({
        "manifest": BASE64.encode(&text),
        "signature": BASE64.encode(key.sign(&text)),
    });
    std::fs::write(path, envelope.to_string() + "\n").map_err(|e| format!("{path}: {e}"))?;
    eprintln!("{path}: {channel} {platform} {version} (build {build})");
    Ok(())
}

fn show(args: &[String]) -> Result<()> {
    let (path, opts) = parse(args)?;
    let key: [u8; 32] = BASE64
        .decode(opts.required("key")?)
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or("--key must be a base64 32-byte public key")?;
    let manifest = open(path, &key)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?
    );
    Ok(())
}

/// Reads and verifies a signed `latest.json`.
fn open(path: &str, public: &[u8; 32]) -> Result<Value> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let envelope: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    let field = |name: &str| -> Result<Vec<u8>> {
        envelope[name]
            .as_str()
            .and_then(|s| BASE64.decode(s).ok())
            .ok_or(format!("{path}: no base64 {name:?}"))
    };
    let manifest = field("manifest")?;
    let signature: [u8; 64] = field("signature")?
        .try_into()
        .map_err(|_| format!("{path}: signature must be 64 bytes"))?;
    stash_crypto::verify_signature(public, &manifest, &signature)
        .map_err(|_| format!("{path}: signature doesn't match this key"))?;
    serde_json::from_slice(&manifest).map_err(|e| format!("{path}: {e}"))
}

fn signing_key(seed: &[u8; 32]) -> DeviceIdentity {
    // Only the Ed25519 half signs; the X25519 half is unused.
    DeviceIdentity::from_secret_bytes(*seed, [0; 32])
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

struct Opts(BTreeMap<String, String>);

impl Opts {
    fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    fn required(&self, name: &str) -> Result<&str> {
        self.get(name).ok_or(format!("missing --{name}"))
    }
}

/// One positional path, then `--name value` pairs.
fn parse(args: &[String]) -> Result<(&str, Opts)> {
    let (path, rest) = args.split_first().ok_or("missing <latest.json>")?;
    let mut opts = BTreeMap::new();
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        let name = flag.strip_prefix("--").ok_or(format!("unexpected argument {flag:?}"))?;
        let value = it.next().ok_or(format!("--{name} needs a value"))?;
        opts.insert(name.to_string(), value.clone());
    }
    Ok((path, Opts(opts)))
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

    #[test]
    fn add_then_show_round_trips_and_keeps_other_platforms() {
        let dir = std::env::temp_dir().join(format!("stash-release-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("app.zip");
        std::fs::write(&file, b"binary").unwrap();
        let latest = dir.join("latest.json");
        let (seed, _) = DeviceIdentity::generate().to_secret_bytes();
        // SAFETY: the only test that touches the environment.
        unsafe { std::env::set_var(KEY_VAR, BASE64.encode(seed)) };
        let args = |platform: &str, build: &str| -> Vec<String> {
            [
                latest.to_str().unwrap(),
                "--channel",
                "dev",
                "--platform",
                platform,
                "--file",
                file.to_str().unwrap(),
                "--version",
                "0.3.0",
                "--build",
                build,
                "--protocol",
                "6",
            ]
            .map(String::from)
            .to_vec()
        };
        add(&args("windows-x64", "10")).unwrap();
        add(&args("android", "11")).unwrap();
        add(&args("windows-x64", "12")).unwrap();

        let manifest = open(latest.to_str().unwrap(), &signing_key(&seed).ed25519_public_bytes()).unwrap();
        assert_eq!(manifest["channel"], "dev");
        assert_eq!(manifest["platforms"]["windows-x64"]["build"], 12);
        assert_eq!(manifest["platforms"]["android"]["build"], 11);
        assert_eq!(manifest["platforms"]["android"]["url"], "files/app.zip");
        assert_eq!(
            manifest["platforms"]["android"]["sha256"],
            "9a3a45d01531a20e89ac6ae10b0b0beb0492acd7216a368aa062d1a5fecaf9cd"
        );

        let mut stable = args("android", "13");
        stable[2] = "stable".into();
        assert!(add(&stable).is_err(), "a dev manifest can't take a stable entry");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
