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

Binding to `127.0.0.1` keeps it off the public interface — only your
reverse proxy (running on the same host, or reachable over its own private
network) talks to it directly.

Point every device's `relay_url` (the argument to
`StashHandle::create_new`/`start_unpaired`/`open` — see `bridge/src/api.rs`)
at wherever your reverse proxy exposes it, e.g. `https://relay.example.com`.

## Reverse-proxying it (Caddy example)

Whatever your existing Caddyfile already looks like, this is the one block
this needs:

```
relay.example.com {
	reverse_proxy 127.0.0.1:7420
}
```

## Operating notes

- **Storage**: blobs live in the `stash-relay-data` Docker volume, swept on
  a 7-day TTL (`BLOB_TTL` in `server/src/lib.rs`) if never ACKed. Mailbox
  entries are purely in-memory and vanish on restart — by design; that's
  the "blind, always-available fallback" the protocol expects, not a
  durable queue. Losing it just means already-online devices catch up via
  their own item logs on next sync, same as any missed delivery window.
- **Updating**: `git pull`, rebuild the image, then
  `docker rm -f stash-relay` and re-run the `docker run` command above —
  the volume persists across that.
- **Logs**: `docker logs -f stash-relay`.
- **Scaling beyond one host**: out of scope for now — the mailbox's
  in-memory ring buffer means multiple relay replicas wouldn't share state.
  A single small VPS/homelab box comfortably serves a personal
  (single-user, multi-device) deployment; revisit if that stops being true.

## Verifying it's alive

```sh
curl -I http://127.0.0.1:7420/mailbox/$(printf '%064x' 1)
# HTTP/1.1 200 OK
```
