//! Update manifests: `latest.json` on the update server is
//! `{"manifest": base64, "signature": base64}`, signed by `stash-release`.
//! The desktop builds also install the update themselves, see `stash_update`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use flutter_rust_bridge::frb;

use super::{ApiError, err};

/// Checks the signature over a manifest against the release public key and
/// returns the manifest's JSON text. All three arguments are base64.
#[frb(sync)]
pub fn open_update_manifest(manifest: String, signature: String, public_key: String) -> Result<String, ApiError> {
    let decode = |what: &str, s: &str| {
        BASE64
            .decode(s.trim())
            .map_err(|_| err(format!("{what} is not base64")))
    };
    let key: [u8; 32] = decode("public key", &public_key)?
        .try_into()
        .map_err(|_| err("public key must be 32 bytes"))?;
    let signature: [u8; 64] = decode("signature", &signature)?
        .try_into()
        .map_err(|_| err("signature must be 64 bytes"))?;
    let manifest = decode("manifest", &manifest)?;
    stash_crypto::verify_signature(&key, &manifest, &signature)
        .map_err(|_| err("the update manifest's signature doesn't match this app's release key"))?;
    String::from_utf8(manifest).map_err(|_| err("manifest is not UTF-8"))
}

/// Whether this build can install updates itself: the portable Windows
/// build, laid out as `stash_update` describes, the macOS bundle or the Linux
/// folder, each where it can write. Not a Linux package.
#[frb(sync)]
pub fn can_install_update() -> bool {
    if cfg!(windows) {
        return layout().is_some_and(|l| l.is_writable());
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    if let Some(bundle) = bundle() {
        return bundle.is_writable();
    }
    false
}

/// Checks the download against the manifest's `sha256` and `size` and
/// installs it. Returns the command to start before quitting: the launcher
/// on Windows, which counts the new version's first start, the helper on
/// macOS and Linux, which waits for this process to exit. Both roll back a version
/// that never starts.
pub fn install_update(package: String, sha256: String, size: u64) -> Result<Vec<String>, ApiError> {
    let package = std::path::Path::new(&package);
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    if let Some(bundle) = bundle() {
        let restart =
            stash_update::bundle::install(package, &sha256, size, &bundle, std::process::id()).map_err(err)?;
        let mut command = vec![restart.program.to_string_lossy().into_owned()];
        command.extend(restart.args);
        return Ok(command);
    }
    let layout = layout().ok_or_else(|| err("this build isn't laid out for updates"))?;
    stash_update::install(package, &sha256, size, &layout).map_err(err)?;
    Ok(vec![
        layout.root.join(stash_update::EXE).to_string_lossy().into_owned(),
        // Makes the new process wait for this one to exit instead of handing
        // over to it as a second instance.
        "--after-update".into(),
    ])
}

/// Records that this version started properly, which lets it remove the
/// version it replaced. Call once the app is up and running, not before:
/// until then, the update can still be rolled back.
pub fn confirm_update_started() {
    if cfg!(windows)
        && let Some(layout) = layout()
    {
        stash_update::confirm_started(&layout);
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    if let Some(bundle) = bundle() {
        stash_update::bundle::confirm_started(&bundle);
    }
}

fn layout() -> Option<stash_update::Layout> {
    stash_update::Layout::of(&std::env::current_exe().ok()?)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn bundle() -> Option<stash_update::bundle::Bundle> {
    stash_update::bundle::Bundle::of(&std::env::current_exe().ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stash_crypto::DeviceIdentity;

    fn signed(text: &[u8]) -> (DeviceIdentity, String, String) {
        let key = DeviceIdentity::generate();
        let signature = BASE64.encode(key.sign(text));
        (key, BASE64.encode(text), signature)
    }

    fn public(key: &DeviceIdentity) -> String {
        BASE64.encode(key.ed25519_public_bytes())
    }

    #[test]
    fn opens_a_manifest_signed_by_the_key() {
        let (key, manifest, signature) = signed(br#"{"channel":"stable"}"#);
        let text = open_update_manifest(manifest, signature, public(&key)).unwrap();
        assert_eq!(text, r#"{"channel":"stable"}"#);
    }

    #[test]
    fn rejects_a_changed_manifest() {
        let (key, _, signature) = signed(br#"{"channel":"stable"}"#);
        let changed = BASE64.encode(br#"{"channel":"dev"}"#);
        assert!(open_update_manifest(changed, signature, public(&key)).is_err());
    }

    #[test]
    fn rejects_another_key() {
        let (_, manifest, signature) = signed(b"{}");
        let other = DeviceIdentity::generate();
        assert!(open_update_manifest(manifest, signature, public(&other)).is_err());
    }

    #[test]
    fn rejects_malformed_input() {
        let (key, manifest, signature) = signed(b"{}");
        assert!(open_update_manifest("not base64!".into(), signature.clone(), public(&key)).is_err());
        assert!(open_update_manifest(manifest.clone(), BASE64.encode([0u8; 10]), public(&key)).is_err());
        assert!(open_update_manifest(manifest, signature, BASE64.encode([0u8; 31])).is_err());
    }
}
