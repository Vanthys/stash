# Deploying the relay

The relay (`stash-server`) is a blind mailbox/blob store — see docs/technical.md
section 4/7. It holds no encryption keys and never sees plaintext; TLS in
front of it is about hiding metadata (mailbox tokens, blob IDs, timing) from
network observers, not about protecting payload content, which is already
sealed before it ever reaches this server.

This assumes you're reverse-proxying it through your own existing setup
(homelab Caddy, nginx, Tailscale, whatever) rather than standing up a
dedicated TLS terminator — so this is just the container itself.

## Build and run

```sh
cd stash
docker build -f server/Dockerfile -t stash-relay .
docker run -d --name stash-relay --restart unless-stopped \
  -p 127.0.0.1:7420:7420 \
  -v stash-relay-data:/var/lib/stash-relay/data \
  stash-relay
```

Or with docker compose (builds the image too):

```sh
cd stash/server
mkdir -p data && sudo chown 10001:10001 data   # the container runs as uid/gid 10001
docker compose up -d --build
```

Binding to `127.0.0.1` keeps it off the public interface — only your
reverse proxy (running on the same host, or reachable over its own private
network) talks to it directly.

In the app, enter wherever your reverse proxy exposes it (e.g.
`https://relay.example.com`, no path) as the relay URL — during onboarding on
the first device, or under Settings → Relay. Devices that join later pick up
the URL and passphrase from the pairing code, so you only type it once.

## Reverse-proxying it (Caddy example)

Whatever your existing Caddyfile already looks like, this is the one block
this needs:

```
relay.example.com {
	reverse_proxy 127.0.0.1:7420
}
```

## Private relay (optional)

By default the relay is public: anyone with a mailbox token or blob id can
use it (technical.md's "blind relay" model — see docs/roadmap.md's "Relay
choice" item for why this app doesn't plan to run one of these for
strangers). To require a passphrase instead:

```sh
# Derive the token. Reading the passphrase from stdin keeps it out of your
# shell history and the process list; surrounding whitespace is ignored
# (the app trims it the same way).
read -rs PASS && echo "$PASS" | docker run --rm -i stash-relay derive-token; unset PASS
# prints a 64-hex-character token

# Recreate the container with it:
docker rm -f stash-relay
docker run -d --name stash-relay --restart unless-stopped \
  -p 127.0.0.1:7420:7420 \
  -v stash-relay-data:/var/lib/stash-relay/data \
  -e STASH_RELAY_ACCESS_TOKENS=<the token from above> \
  stash-relay
```

With compose, put `STASH_RELAY_ACCESS_TOKENS=<token>` into `server/.env`
instead and run `docker compose up -d`.

`STASH_RELAY_ACCESS_TOKENS` takes a comma-separated list if you want several
independently-revocable passphrases accepted at once. The relay never sees
or stores the passphrase itself, only the derived token — the same
derivation (`stash_crypto::derive_relay_token`, PBKDF2-HMAC-SHA256, 600k
rounds) runs client-side from whatever passphrase gets typed into the app's
onboarding/settings relay fields, so as long as both sides start from the
same passphrase they agree on the same token without it ever crossing the
wire. Unset (or empty) `STASH_RELAY_ACCESS_TOKENS` keeps today's public
behavior.

## Operating notes

- **Storage**: blobs live in the `stash-relay-data` Docker volume, swept on
  a 7-day TTL (`BLOB_TTL` in `server/src/lib.rs`) if never ACKed. Mailbox
  entries are purely in-memory and vanish on restart — by design; that's
  the "blind, always-available fallback" the protocol expects, not a
  durable queue. Losing it just means already-online devices catch up via
  their own item logs on next sync, same as any missed delivery window.
- **Updating**: `git pull`, rebuild the image, then
  `docker rm -f stash-relay` and re-run the `docker run` command above (or
  just `docker compose up -d --build`) — the data persists across that.
- **Logs**: `docker logs -f stash-relay`.
- **Scaling beyond one host**: out of scope for now — the mailbox's
  in-memory ring buffer means multiple relay replicas wouldn't share state.
  A single small VPS/homelab box comfortably serves a personal
  (single-user, multi-device) deployment; revisit if that stops being true.

## Verifying it's alive

```sh
curl -I http://127.0.0.1:7420/mailbox/$(printf '%064x' 1)
# HTTP/1.1 200 OK   (public relay)
# HTTP/1.1 401 ...  (private relay: it's up, and rejecting unauthenticated requests)

# Private relay, with a token:
curl -I -H "Authorization: Bearer <token>" http://127.0.0.1:7420/mailbox/$(printf '%064x' 1)
# HTTP/1.1 200 OK
```

In the app, a relay problem shows up as a banner on the home screen
("Background sync is failing: ...") or on the pairing screen: a 401 means the
passphrase doesn't match, a 404 means the URL doesn't point at the relay's
root.
