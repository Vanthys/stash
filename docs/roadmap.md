# Roadmap & Known Limitations

What Stash doesn't do yet, what it deliberately never will, and what's
planned, so a limitation reads as a decision instead of something to
rediscover in the code.

## Known limitations

- **iOS builds aren't wired up.** Windows, Linux, macOS and Android build
  and bundle `stash-bridge`. iOS only has Flutter's scaffolding.
- **Thumbnails need a C library.** They're lossy WebP, encoded by libwebp
  through the `webp` crate, which compiles libwebp from source with `cc`. So
  the app build needs a C compiler on every target. The pure-Rust
  `image-webp` encoder only does lossless, which is barely smaller than PNG.
  A pure-Rust lossy encoder would remove the dependency.
- **Background sync is opt-in, and only runs while the app is open.** No OS
  background fetch or push wakeups. Deliberate: a fixed-interval poller
  gives the relay a stable per-device timing signal, which defeats the
  per-epoch `mailbox_token` rotation (technical.md §9.2/§9.6). Revisit with
  jittered polling, or once direct sync reduces relay use. On desktop, the tray
  can keep the app running with its window closed.
- **LAN discovery needs multicast.** Devices find each other over mDNS,
  which some networks (guest Wi-Fi, client isolation) block. They then sync
  through the relay, or not at all without one. Apple targets will also need
  the multicast entitlement and a local network usage description.
- **LAN catch-up resends everything.** When a device shows up on the
  network, each peer sends it every item, removal and group name, not just
  what it lacks. Fine for a personal stash; a state-vector exchange would
  scale better.
- **The relay is lossy, by design.** Its mailboxes are in memory unless
  the operator turns persistence on, and it drops what is old or over its
  limits. The relay stays disposable. Devices compare digests and fetch
  what they lack instead of the relay guaranteeing storage, so a lost
  message shows up late, by up to the digest interval (30 minutes).
- **The `synced` flag doesn't know about digests.** An item reads as
  synced once it was handed to the relay, not once a member's digest
  shows it arrived.
- **Tombstones are kept forever.** They could be dropped once every
  member's digest has them.
- **Web is not a target.** `app/web/` is unused scaffolding: no wasm build,
  several plugins without web support. Every paired device is a full,
  equal member (technical.md §9.1), and browser storage has no hardware
  protection and is exposed to XSS, which is too weak for that. `app/web/`
  should be removed, not fixed.

## Planned

Roughly in priority order.

### 1. Direct sync
- **Beyond LAN:** NAT traversal (STUN/TURN/hole punching). A TURN fallback
  is another relay, so this means reaching the relay less, not removing it.
  It only helps when both devices are online at once.

### 2. Project hygiene
- `dart format` check in CI. The Dart code isn't consistently formatted yet.
- More app-side tests. Few cover `StashService`, pairing or sync from Dart.

## Decisions

- **One relay per group, chosen explicitly, or none.** Self-hosted or run
  by someone the group trusts. Rejected: relay federation (needs trust and
  discovery between operators) and multi-relay redundancy (multiplies
  attachment storage). Relay settings stay local to each device, not in the
  CRDT log, so a compromised member can't redirect the group. Pairing
  hands them to the new device, sealed.
- **No public relay, on principle.** A blind relay isn't a liability
  shield: US Section 230 excludes federal criminal law, the EU's DSA
  imposes notice-and-action duties regardless of encryption, and hosting
  providers suspend abuse-flagged accounts long before that's argued.
  Abuse resistance (proof of work or similar) is deferred for the same
  reason.
- **No relay is a valid permanent setup**, not a fallback.
  `MailboxClient::disabled()` fails every call with `NoRelayConfigured`, so
  call sites need no special case. A group without a relay syncs whenever
  its devices share a network.
- **Encryption at rest is application-level AEAD**, on every platform: the
  item log, epoch store and thumbnails are sealed under a per-install
  `StorageKey` kept in the system keyring. Membership stays plaintext, since
  it's broadcast anyway. Chosen over SQLCipher to avoid an OpenSSL
  dependency in the cross-compile setup.
- **Relay passphrase auth is hand-rolled PBKDF2-HMAC-SHA256** (600k rounds)
  on the existing `hmac`/`sha2`. The `pbkdf2` crate pulled in older major
  versions of both.
- **`desktop_drop` is vendored without its Android entry**
  (`app/third_party/desktop_drop/`). Its Gradle setup and
  `receive_sharing_intent`'s need opposite `android.builtInKotlin` values,
  and Flutter can't exclude a plugin per platform. See
  `app/third_party/README.md` for retiring it.
