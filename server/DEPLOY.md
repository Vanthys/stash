# Running the relay

The relay is a blind mailbox: it stores encrypted messages and blobs and
never sees plaintext or keys. TLS in front of it only hides metadata.

## Quickstart

The image is published to `ghcr.io/vanthys/stash-relay`, which is private.
Log in once with a classic personal access token that has the
`read:packages` scope:

```sh
echo <token> | docker login ghcr.io -u <github-user> --password-stdin
```

Then, with `compose.yml` (and optionally `.env.example`) in a directory:

```sh
mkdir -p data && sudo chown 10001:10001 data   # the container runs as uid 10001
cp .env.example .env                           # optional: only for a private relay
docker compose up -d
```

`:main` follows the main branch. Pin a release with `:<version>` or a
commit with `:sha-<short>` instead.

To build from source instead, from the repository root:

```sh
docker build -f server/Dockerfile -t ghcr.io/vanthys/stash-relay:main .
```

It listens on `127.0.0.1:7420`. Put your reverse proxy in front of it, for
example with Caddy:

```
relay.example.com {
	reverse_proxy 127.0.0.1:7420
}
```

In the app, enter `https://relay.example.com` (no path) as the relay URL.
Devices that join later pick it up from the pairing code.

## Private relay

By default anyone can use the relay. To require a passphrase:

```sh
docker compose run --rm stash-relay derive-token 'your passphrase'
# prints a 64-character token
```

Put it in `.env` as `STASH_RELAY_ACCESS_TOKENS=<token>`, run
`docker compose up -d`, and enter the same passphrase in the app. The relay
only stores the token, never the passphrase. For several independent
passphrases, list several tokens separated by commas.

## Check that it works

```sh
curl -I http://127.0.0.1:7420/mailbox/$(printf '%064x' 1)
```

`200` means it's up (public relay). `401` means it's up and private: add
`-H "Authorization: Bearer <token>"` to get `200`.

For monitoring, `/health` needs no token and reports the relay and protocol
versions:

```sh
curl http://127.0.0.1:7420/health
# {"status":"ok","version":"0.1.0","protocol":2}
```

## Troubleshooting

| Symptom in the app | Cause |
|---|---|
| `502` | The proxy is up but the container isn't: `docker compose ps`, `docker compose logs`. Also check `data/` ownership. |
| `401` | Passphrase doesn't match the relay's token. |
| `404` | The URL has a path; it must point at the relay's root. |

## Notes

- Blobs live in `data/` and expire after 7 days if never fetched. Mailbox
  entries are in memory only and vanish on restart; devices catch up from
  their own logs on the next sync.
- Update: `docker compose pull && docker compose up -d`. Logs:
  `docker compose logs -f`. The log starts with a stash logo and the relay
  and protocol versions, so you can tell the instance apart; set
  `STASH_RELAY_BANNER=false` (or `0`, `no`, `off`) to turn the logo off.
- One instance only: the in-memory mailbox isn't shared between replicas.
- The image is just the static binary, with no shell, so `docker exec … sh`
  won't work. Use the logs, or inspect `data/` from the host.
