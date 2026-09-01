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
  relay exactly this kind of correlation. Revisit once direct sync (below)
  reduces relay dependence, or with randomized/jittered polling as an interim
  step if periodic background sync becomes necessary before then.
- **LAN-direct sync is built but not actually used.** `core/transport::direct`
  (TCP framing) and `core/engine::sync::send_to_peer`/`recv_over_direct` are
  real and tested, and `BackgroundSync` wires up the *inbound* half
  end-to-end (`sync_start`'s `direct_listen_addr` will accept and apply a
  direct connection). But nothing in `bridge/src/api.rs` ever calls
  `send_to_peer` — every outbound send (`item_add`, `item_edit`,
  `member_remove`, pairing, everything) goes exclusively through
  `sync::broadcast`, i.e. the relay. There's also no mDNS discovery
  (`core/transport/src/lib.rs` says so explicitly) to learn a peer's LAN
  address even if something did call `send_to_peer`. Net effect: two devices
  on the same LAN today still go through the relay for every sync, same as
  two devices on opposite sides of the world — this is a real gap, not a
  documented trade-off, and needs both pieces (outbound dial wiring + mDNS)
  before "LAN-direct" is true in the running app, not just in `core/engine`'s
  test suite.
- **The relay's mailbox store is purely in-memory, by design.** It's meant
  to stay stateless and disposable — end devices re-announce/resubmit rather
  than the relay guaranteeing durable storage. Not a gap to "fix" with
  persistence; a property to preserve.
- **Web is not a target.** `app/web/` exists only as unused Flutter
  scaffolding. There's no wasm build pipeline (nothing produces the
  `.wasm` artifact `frb_generated.web.dart` expects) and several platform
  packages (`mobile_scanner`, `desktop_drop`, `receive_sharing_intent`, ...)
  have no or partial web support. More importantly, the trust model treats
  every paired device as an equal, unsupervised member that can add or
  remove any other member (technical.md §9.1); browser storage (IndexedDB/
  localStorage) has no hardware-backed protection and is exposed to any XSS
  in that origin, which is a materially worse failure mode for a full
  member than a compromised native device. `app/web/` should eventually be
  removed rather than fixed.

## Planned

Roughly in priority order.

### 1. Relay choice: onboarding UX (auth + optionality itself are done — see below)
Currently there's exactly one deployed relay, hardcoded as the app's default.
Considered and explicitly **rejected**: relay federation (relays replicating
messages to each other) and multi-relay push/poll redundancy (a group
tracking a *list* of relays and using all of them). Both solve "don't depend
on one relay" but cost real protocol/relay complexity — replication needs a
trust/discovery protocol between relay operators that's a bigger problem
than the one it solves, and even simple redundancy multiplies attachment
storage cost across every relay in the list. Decided instead: **a
group uses exactly one relay it explicitly chose, or none at all**,
self-hosted or run by someone the group trusts — closer to a private
BitTorrent tracker than a public service.

The auth mechanism and no-relay support this needed are built (see "Done"
below); what's left is surfacing them fully in the app:

- **Onboarding lets you pick a relay, with no silent default — but doesn't
  require one.** Enter a relay URL (+ optional passphrase for a private
  one), leave it blank for purely local use, or self-host — see item 3
  below for making the self-host path painless. This retires the hardcoded
  `stash-relay.skumantz.dev` default in `identity_store.dart`. Caveat
  surfaced directly in the onboarding copy: pairing a second device with no
  relay configured leaves no way for the two to actually sync yet (see
  item 2 — direct sync isn't wired into the app).
- **Convenience without syncing relay config through the group's CRDT log**
  (deliberately kept local-only — see "Done" below for why): the app's
  pairing flow could bundle the relay URL+passphrase into the same QR as
  `PAIR_REQUEST`, purely as an app-layer nicety — no protocol/schema change,
  so a newly paired device still doesn't have to be told the relay
  credentials over a second channel. Not yet implemented.
- **Public-relay abuse resistance (proof-of-work or similar) is explicitly
  deferred** — a future problem, only relevant if a relay is ever meant to
  be reachable by strangers, which is not the model above.
- **No public relay operation is planned, on principle, not just for now.**
  A blind relay is not a liability shield: Section 230 in the US carves out
  federal criminal law, the EU's DSA imposes notice-and-action duties on
  hosts largely regardless of encryption, and in practice a hosting
  provider suspends an abuse-flagged account long before any of that gets
  argued. Public BitTorrent trackers already lived this history — the ones
  that survived are the private, invite-only ones. "Self-host or use a
  relay run by someone you actually know" isn't a stepping-stone to a public
  service; it's the intended end state.

### 2. Direct sync: make LAN-direct real, then extend beyond LAN
Two separate pieces of work, in order:

- **Wire up what already exists.** `core/engine::sync::send_to_peer` and
  `core/transport`'s mDNS-less direct TCP path are built and tested (see
  "known limitations" above) but unused by the app — nothing calls
  `send_to_peer` outbound, and there's no mDNS to supply a peer address.
  This is the cheaper, more contained half: wire the app to actually attempt
  a direct connection when it can, and add mDNS presence broadcast/discovery
  (`core/transport`'s own `// TODO: mDNS presence broadcast/discovery`).
- **Direct sync beyond LAN** — the bigger, separate problem: real NAT
  traversal (STUN/TURN/hole-punching), not just "skip the relay when on the
  same network." A TURN-style fallback is structurally another relay, so
  this likely means "cheaper to reach a relay less often" rather than
  "eliminate relays" — and it only ever helps when both devices are online
  at the same time, never the offline-delivery case the mailbox exists for.

### 3. In-app "reset local data"
No in-app recovery currently exists for a stash that fails to open (an
incompatible local store from an earlier schema, corruption, ...) — the only
fix today is manually clearing the app's data directory and
`flutter_secure_storage` outside the app (on Windows,
`%APPDATA%\<CompanyName>\<ProductName>\`, e.g. `com.vanthys\stash`; other
platforms differ). `bootstrap()` at least degrades gracefully now (falls
back to onboarding with the error shown, rather than crashing the app on
launch — see `StashService.bootstrapError`), but there's still no button
that does the deletion for you. Should wipe: `IdentityStore`'s secure-storage
keys (identity, storage key, relay URL/passphrase, device nicknames),
`SharedPreferences` (background-sync toggle), and the on-disk `dataDir`
(SQLite stores + blobs) — all of it, since a partial reset (e.g. clearing
identity but not `dataDir`) would leave stale, undecryptable rows a fresh
identity's new `storageKey` can't read either.

### 4. Project hygiene, once the feature set settles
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
- **Private-relay passphrase auth.** `stash_crypto::derive_relay_token`
  derives a bearer token from a human-chosen passphrase via single-block
  PBKDF2-HMAC-SHA256 (600k rounds, OWASP 2023 guidance) — implemented
  directly against the `hmac`/`sha2` already in that crate rather than
  adding the `pbkdf2` crate, which as of writing depends on an older
  `digest`/`hmac` major version than the rest of `stash-crypto` uses.
  `stash_transport::MailboxClient::with_auth` sends it as `Authorization:
  Bearer <hex>` on every request; `None` (or an empty passphrase, from
  `bridge/src/api.rs`'s `create_new`/`start_unpaired`/`open`) behaves
  exactly like the existing `new` — no header, today's public-relay
  behavior, unchanged. `stash-server`'s `AppState::open_private` +
  `require_access_token` middleware check a configured set of accepted
  tokens in constant time, driven by the relay operator via a new
  `STASH_RELAY_ACCESS_TOKENS` env var (comma-separated hex, `main.rs`);
  unset behaves like today's `AppState::open` (fully public, unauthenticated
  — `open` now delegates to `open_private(dir, None)`). Deliberately *not*
  wired into onboarding yet or synced through the group's CRDT log — see
  "Planned" item 1 for both: the local-only-config decision avoids
  inheriting the flat-trust redirection issue already noted for
  membership/epoch rotation (§9.1), since there's no shared mutable state
  for a compromised member to redirect.
- **A relay is fully optional, not just defaultless.** Purely local,
  single-device use is a legitimate permanent choice, not a fallback state —
  `stash_transport::MailboxClient::disabled()` fails every method
  immediately with `TransportError::NoRelayConfigured`, no network attempted,
  rather than requiring `Option<MailboxClient>` handling at each of the ~15
  call sites in `bridge/src/api.rs`/`core/engine::background` (all of which
  already treat sync failures as best-effort — logged and swallowed, or
  surfaced as a plain error message — so a disabled client needed zero
  special-casing there). `bridge/src/api.rs`'s `create_new`/`start_unpaired`/
  `open` take `relay_url: Option<String>`; the background poll loop
  specifically suppresses logging `NoRelayConfigured` (an expected steady
  state, not a recurring failure worth alarming on). On the Dart side,
  `IdentityStore.relayUrl()`/`saveRelayUrl` are fully nullable — `null`/empty
  means no relay, cleanly, in both onboarding and settings. Still true today
  (see "known limitations" above): a *paired, multi-device* group with no
  relay configured has no working sync path at all until direct sync (item 2
  below) lands — onboarding says so explicitly rather than silently doing
  nothing.
- **A failed `bootstrap()` no longer crashes the app on launch.** Opening an
  existing stash (`StashHandle.open`) is now wrapped in try/catch in
  `StashService.bootstrap()` — previously an unhandled exception there (e.g.
  a local store from an incompatible earlier format) took down the whole
  app via an uncaught `Future` error, since `main.dart` calls `bootstrap()`
  fire-and-forget. Now it falls back to onboarding with the reason recorded
  in `StashService.bootstrapError` and shown as a banner on
  [OnboardingPage], instead of silently forgetting the stash or crashing.
  There's still no in-app fix for *why* it failed — see "Planned" item 3.
- **`desktop_drop` is gated off the Android build entirely**, not just
  unused there. It's a desktop-drag-target plugin whose own
  `android/build.gradle` is incompatible with this project's AGP 9 +
  `android.builtInKotlin=false` combination — confirmed there's no
  compatible middle ground: flipping `android.builtInKotlin=true` fixes
  desktop_drop but breaks `receive_sharing_intent` (which unconditionally
  applies the now-forbidden `kotlin-android` plugin), so the two plugins
  are on opposite sides of Flutter's built-in-Kotlin migration and no
  single project-wide flag satisfies both. Since Flutter has no per-consumer
  "use this pub dependency on every platform except X" mechanism for a
  non-federated plugin, the actual fix is `app/third_party/desktop_drop/`
  — a vendored copy (`dependency_overrides` in `app/pubspec.yaml`) whose
  `pubspec.yaml` simply omits the `android` platform entry, so Flutter's
  plugin resolution never generates an Android entry for it at all (nothing
  `include()`s it in Gradle, nothing references it from the generated
  plugin registrant). See `app/third_party/README.md` for how to retire
  this once upstream fixes it.
- **Every caught `ApiError` shows its real message, everywhere.** FRB's
  generated `ApiError` Dart class (`app/lib/src/rust/api.dart`) has no
  `toString()` override, so an unguarded `'$e'`/`e.toString()` on one
  renders as `Instance of 'ApiError'` — this is what actually crashed
  `bootstrap()` before that was fixed. Centralized as
  `app/lib/src/core/utils/describe_error.dart`'s `describeError()`, used at
  every catch site across the app (onboarding, pairing, compose, devices,
  the share-intent handler, item viewer) instead of each duplicating the
  `is ApiError` check inline.
- **Pairing defaults to the QR/auto-poll path, not manual paste.**
  `_PasteField` (`app/lib/src/features/pairing/pairing_page.dart`) now
  shows "Scan QR code" as the prominent primary action when camera scanning
  is available, with the paste textbox collapsed behind an "enter manually"
  toggle. `_JoinTab` goes further: with a relay configured, the entire
  scan/paste section starts collapsed behind "Having trouble? Provide it
  manually" (the expected path is `_poll()` finishing on its own); with no
  relay configured, it's shown directly instead, since then it's the only
  path (scanning still needs no network — only paste does) and the
  "waiting for automatic response" messaging would otherwise be actively
  misleading. Also: `PairingPage(joiningFresh: true)` (reached right after
  `startUnpairedStash()`) now shows only the "Join a stash" flow, no tab bar
  — there's nothing to invite anyone into from a stash you're still trying
  to join yourself.
- **Onboarding has a "Development shortcut" to prefill the relay URL.**
  Collapsed by default, with a warning that it points at a shared
  development relay with no uptime guarantee — not a silent default (the
  field is still empty until this is explicitly opened and used), just a
  faster path while actively developing the app. `server/DEPLOY.md` also
  gained a `stash-server derive-token <passphrase>` CLI mode so an operator
  can actually compute a `STASH_RELAY_ACCESS_TOKENS` value without writing
  Rust. Kept deliberately unobtrusive — a small "Development shortcut" text
  link at the very bottom of the page, not a bordered/expandable section
  competing with the actual onboarding flow.
- **Backing out of "join a stash" before pairing succeeds doesn't leave a
  lone local stash behind.** Clicking "Join an existing stash" immediately
  persists a real (if unpaired) identity + local storage — necessary since
  generating the pairing request needs a real `Engine`. Previously nothing
  undid that if pairing was abandoned (closing the tab, hitting system
  back, or the app being reopened later): `bootstrap()` would silently
  reopen it as an ordinary, if group-less, "ready" stash — exactly the
  unintended "set up for local" state this item is about. `PairingPage`'s
  `joiningFresh` branch now has a back/cancel action (`PopScope`-guarded,
  so the system back gesture doesn't bypass it) that calls
  `StashService.cancelJoinAttempt()` →
  `IdentityStore.wipeUnpairedAttempt()`, which clears the identity, storage
  key, relay config, *and* deletes the on-disk `dataDir` — safe specifically
  because nothing of value can exist yet at that point. Deliberately
  narrower than the still-unbuilt general "reset local data" item above:
  this one is only ever safe to call on a stash that never actually
  finished pairing. Fixed the mirror-image gap while in here too: there was
  previously no navigation to `HomePage` once pairing *did* succeed either
  (`_JoinTab`'s "Paired!" screen was a dead end) — `onPaired` now handles
  both directions.
