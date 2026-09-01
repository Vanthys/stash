# Roadmap & Known Limitations

This is a living record of what Stash deliberately doesn't do yet, what it
deliberately never will, and what's planned. It exists so a limitation reads
as a stated decision, not something a future contributor (including future
us) has to rediscover by reading code.

## Known limitations (current, not blocking)

- **iOS / macOS builds are unwired.** Windows, Linux, and Android all have a
  real build step that compiles `stash-bridge` and bundles the native
  library; iOS has only Flutter's default scaffolding. No Apple hardware is
  currently available to develop/test this, so it stays unaddressed until
  that changes.
- **Local storage is unencrypted on Android/iOS, by design.** The SQLite
  item catalog and epoch store (`core/storage`) are encrypted at rest on
  desktop (see "Done" below) but not on mobile: per-app sandboxing plus
  default full-disk encryption already cover the same leak paths there, so
  an app-level key wouldn't add a real boundary — the goal is easy access to
  your own synced data, not protecting it *from* the device it's already
  decrypted on.
- **Background sync is intentionally not always-on.** Sync only runs while
  the app is foregrounded or the background-sync toggle is explicitly
  enabled — there's no OS background-fetch/push-wakeup integration on any
  platform. This is deliberate, not just unbuilt: a persistent, fixed-interval
  poller against the relay hands the relay a stable per-device *timing*
  signal even though `mailbox_token` itself rotates every epoch (see
  technical.md §9.2/§9.6) — the whole point of that rotation is denying the
  relay exactly this kind of correlation. Revisit once direct P2P (below)
  reduces relay dependence, or with randomized/jittered polling as an interim
  step if periodic background sync becomes necessary before then.
- **The relay's mailbox store is purely in-memory, by design.** It's meant
  to stay stateless and disposable — end devices re-announce/resubmit rather
  than the relay guaranteeing durable storage. Not a gap to "fix" with
  persistence; a property to preserve.
- **Web is not a target.** `app/web/` exists only as unused Flutter
  scaffolding. There's no wasm build pipeline (nothing produces the
  `.wasm` artifact `frb_generated.web.dart` expects) and several platform
  packages (`mobile_scanner`, `desktop_drop`, `receive_sharing_intent`, …)
  have no or partial web support. More importantly, the trust model treats
  every paired device as an equal, unsupervised member that can add or
  remove any other member (technical.md §9.1); browser storage (IndexedDB/
  localStorage) has no hardware-backed protection and is exposed to any XSS
  in that origin, which is a materially worse failure mode for a full
  member than a compromised native device. `app/web/` should eventually be
  removed rather than fixed.

## Planned

Roughly in priority order.

### 1. Relay decentralization & reduced relay dependence — the big one
Currently there's exactly one deployed relay, and the app hardcodes it as a
default. Goal: reduce structural dependence on any single relay instance.
Bundles together:

- **Relay-side GC / housekeeping** and a smaller, more efficient runtime.
- **Multi-relay support** — devices choosing a relay (e.g. nearest by some
  distributed load-balancing scheme) rather than one hardcoded operator.
  Open question to resolve when scoping this: relay selection can itself
  become a correlatable signal if done naively, stacking with `control_token`
  already being intentionally stable across epochs (§9.6) — needs its own
  unlinkability consideration, not just "pick the fastest one."
- **Relay authentication** (proof-of-work / proof-of-stake) to replace the
  current "possession of a token is sufficient" model — trades against the
  relay's current deliberate statelessness, so needs a decision on whether
  this lives in the protocol or as opt-in relay-operator policy.
- **Direct device-to-device sync beyond LAN**, to avoid the relay
  altogether when possible. Needs real NAT traversal (STUN/TURN/hole
  punching) — a different problem than today's mDNS + mTLS LAN-only direct
  path. A TURN-style fallback is structurally another relay, so this may
  end up meaning "many small relays" rather than "no relay" — worth naming
  precisely when scoped.

This item warrants its own design pass before implementation starts.

### 2. Project hygiene, once the feature set settles
Deliberately deferred until after the above, not because it doesn't matter:

- CI (`.github/workflows`): `cargo fmt --check`, `cargo clippy`,
  `dart format --set-exit-if-changed`, `flutter analyze`, plus `cargo test`
  / `flutter test`. `justfile` currently has no lint/fmt-check targets to
  even gate manually.
- App-side test coverage — currently one widget test; nothing exercises
  `StashService`, pairing, item CRUD, or sync from the Dart side (Rust-side
  coverage via `bridge/src/api_tests.rs` etc. is solid on its own).
- Third-party license notices, generated from `Cargo.lock` / `pubspec.lock`
  alongside the MIT `LICENSE` already in the repo root.

## Done

- **HLC-based `modified_at`** (technical.md §5) — clock-skew-safe LWW
  conflict resolution, implemented in `core/crdt/src/hlc.rs`.
- **MIT `LICENSE`** added at the repo root; may change later.
- **Desktop-only local encryption at rest.** `core/storage`'s item log
  (`ItemOpStore`) and epoch store (`EpochStore`) are AEAD-sealed under a
  caller-supplied `StorageKey` before touching disk — the whole `ItemOp`
  (content, attachment blob keys) and the group's `epoch_secret`, not just
  select fields. `MembershipOpStore` is deliberately left plaintext (device
  ids/public keys/signatures are already broadcast, non-confidential by
  protocol design). On the Dart side, `IdentityStore.storageKey()` generates
  a random 32-byte key once per install and persists it via
  `flutter_secure_storage` (DPAPI/Keychain/libsecret), the same path as the
  device identity keys — no password prompt, transparent at startup. Chose
  application-level AEAD (reusing `stash-crypto`'s existing pure-Rust
  `chacha20poly1305`) over SQLCipher specifically to avoid adding an OpenSSL
  dependency to a cross-compilation pipeline (4 Android ABIs via `cargo
  ndk`, plus Windows/Linux/macOS) that currently works without one.
