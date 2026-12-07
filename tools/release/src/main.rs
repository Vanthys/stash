//! Packages builds and signs the manifests the app checks
//! (`<update url>/<channel>/latest.json`). CI runs `package` on each platform,
//! then `site` on the update site's folder (.github/workflows/app-builds.yml).
//!
//!   stash-release keygen
//!   stash-release package <windows|linux|android> --build <n> [--out <dir>]
//!   stash-release site <dir> --channel <c> --build <n> --packages <dir>
//!       --releases <url> --tag <tag>
//!   stash-release add <latest.json> --channel <c> --platform <p> --file <path>
//!       --version <v> --build <n> --protocol <n> [--notes <file.md>] [--url <url>]
//!       [--commit <id>]
//!   stash-release show <latest.json> --key <public key>
//!
//! `add` and `show` work on a local `latest.json`, for fixing one by hand.

mod manifest;
mod package;
mod site;

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use stash_crypto::DeviceIdentity;

pub type Result<T> = std::result::Result<T, String>;

const SEED_VAR: &str = "STASH_RELEASE_KEY";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or_default();
    let result = match args.first().map(String::as_str) {
        Some("keygen") => keygen(),
        Some("package") => package::run(rest),
        Some("site") => site::run(rest),
        Some("add") => add(rest),
        Some("show") => show(rest),
        _ => Err("usage: stash-release keygen | package <platform> --build <n> | site <dir> ... | add <latest.json> ... | show <latest.json> --key <key>".into()),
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
    println!("# For .env. Keep the seed secret, and back it up: installed apps only accept");
    println!("# updates signed with it.");
    println!("STASH_UPDATE_KEY={}", manifest::public_key(&seed));
    println!("{SEED_VAR}={}", BASE64.encode(seed));
    Ok(())
}

fn add(args: &[String]) -> Result<()> {
    let (path, opts) = parse(args)?;
    let file = opts.required("file")?;
    let build = opts
        .required("build")?
        .parse()
        .map_err(|_| "--build must be a number")?;
    let protocol = opts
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
    let seed = std::env::var(SEED_VAR).map_err(|_| format!("set {SEED_VAR} to the secret seed"))?;
    let seed = manifest::parse_seed(&seed)?;
    let public = manifest::parse_public_key(&manifest::public_key(&seed))?;

    let existing = match std::fs::read_to_string(path) {
        Ok(text) => Some(manifest::open(&text, &public).map_err(|e| format!("{path}: {e}"))?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{path}: {e}")),
    };
    let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    let version = opts.required("version")?;
    let channel = opts.required("channel")?;
    let platform = opts.required("platform")?;
    let entry = manifest::Entry {
        version,
        build,
        protocol,
        notes: &notes,
        url: &url,
        commit: opts.get("commit"),
        older_than: &[],
        file: &bytes,
    };
    let signed = manifest::update(existing, channel, platform, &entry, &seed)?;
    std::fs::write(path, signed).map_err(|e| format!("{path}: {e}"))?;
    eprintln!("{path}: {channel} {platform} {version} (build {build})");
    Ok(())
}

fn show(args: &[String]) -> Result<()> {
    let (path, opts) = parse(args)?;
    let key = manifest::parse_public_key(opts.required("key")?)?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let manifest = manifest::open(&text, &key).map_err(|e| format!("{path}: {e}"))?;
    println!(
        "{}",
        serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?
    );
    Ok(())
}

pub struct Opts(BTreeMap<String, String>);

impl Opts {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    fn required(&self, name: &str) -> Result<&str> {
        self.get(name).ok_or(format!("missing --{name}"))
    }
}

/// One positional argument, then `--name value` pairs.
pub fn parse(args: &[String]) -> Result<(&str, Opts)> {
    let (first, rest) = args.split_first().ok_or("missing argument")?;
    let mut opts = BTreeMap::new();
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        let name = flag.strip_prefix("--").ok_or(format!("unexpected argument {flag:?}"))?;
        let value = it.next().ok_or(format!("--{name} needs a value"))?.clone();
        opts.insert(name.to_string(), value);
    }
    Ok((first, Opts(opts)))
}
