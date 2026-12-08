# Larus Messaging

WebSocket topic bus and Firebase Cloud Messaging relay in one self-hosted Rust binary
(~20 MB Docker image), with a Svelte admin console. Replaces `rfid-service` (ws.larus.id)
and `fcm-service` (fcm.larus.id) from larus-compro, and stays wire-compatible with both.

- **Admin** — WebSocket clients, FCM clients and Firebase projects (service-account JSON
  uploaded in the browser, stored in the encrypted DB). Replaces `RFID_USERS`, `FCM_USERS`
  and the mounted Firebase key file. Root manages other admins.
- **Dashboard** — live connections and topics, messages per hour/day, FCM failures and
  latency, rejected logins, top clients and topics, recent activity (kept 30 days).
- **Examples** — a live WebSocket tester, an FCM test push, and copy-paste code for
  browser, Python, Android and curl.
- **Docs** — HTTP and WebSocket reference (also readable signed out at `/#/docs`).

## Endpoints

| | Auth | |
|---|---|---|
| `WS /ws` | first frame `{username, password, subscribe}` | topic bus, same protocol as rfid-service |
| `POST /publish` | Basic (WS client) | `{topic, message}` → `{delivered}` |
| `POST /notify` | Basic (FCM client) | same body and rules as fcm-service (`kind: message \| call`) |
| `POST /subscribe`, `/unsubscribe` | Basic (FCM client) | `{token, topic}` |
| `POST /send` | Basic | `{ws?: {...}, fcm?: {...}}` both channels in one call |
| `GET /health` | none | `{"status":"ok"}` |

Full reference in the app under **Docs**.

## Security

Same model as larus-vault: SQLCipher-encrypted database (`DB_KEY`), Argon2id admin
passwords, refresh token in an `HttpOnly` `SameSite=Strict` cookie, access token in memory,
max 5 sessions, login rate limiting, audit log, strict CSP, distroless non-root read-only
container. Client passwords are stored as HMAC-SHA256 keyed by `SECRET_KEY`
(fast enough for every request and socket), plus the password itself inside the encrypted
database so admins can copy it (each copy is audited); repeated failures per IP+client are blocked
for 15 minutes.

## Quick start

No need to clone the repository. Create a folder with two files:

```bash
mkdir larus-messaging && cd larus-messaging
```

**`compose.yml`**

```yaml
services:
  messaging:
    image: rusydianaabdullah/larus-messaging:latest
    container_name: larus-messaging
    restart: unless-stopped
    env_file: .env
    environment:
      DB_PATH: /data/messaging.db
    volumes:
      - ./data:/data
    # Bound to localhost only: put your reverse proxy (nginx/Caddy/Traefik) in front for HTTPS.
    ports:
      - "127.0.0.1:${HOST_PORT:-8080}:8080"
    read_only: true
    tmpfs:
      - /tmp
    cap_drop: [ALL]
    security_opt:
      - no-new-privileges:true
    mem_limit: 256m
    pids_limit: 100
    logging:
      driver: json-file
      options: { max-size: "10m", max-file: "3" }
```

**`.env`** (generate `DB_KEY` and `SECRET_KEY` with `openssl rand -hex 32`)

```bash
APP_URL=https://ws.example.com
DB_KEY=<64 hex characters>        # SQLCipher key — back it up separately!
SECRET_KEY=<64 hex characters>
ROOT_USERNAME=admin
ALLOWED_ORIGINS=*                 # or a comma-separated list of browser origins
```

Start it:

```bash
mkdir -p data && sudo chown 65532:65532 data   # the container runs as non-root user 65532
docker compose up -d
docker compose logs messaging     # copy the FIRST-TIME SETUP code
```

Open the site, choose **First-time setup**, then add clients in **Admin** and your
Firebase service-account JSON in **Admin › Firebase projects**.

Image: `rusydianaabdullah/larus-messaging` on Docker Hub.

### Migrating from rfid-service / fcm-service

1. Put the old `RFID_USERS` / `FCM_USERS` in `.env` for the first start: they are imported
   as clients (a name in both lists with the same password becomes one client with both
   channels). Remove them afterwards.
2. In Admin › Firebase projects, upload the service-account JSON.
3. Point both `ws.larus.id` and `fcm.larus.id` at this container. Paths are unchanged
   (`/ws`, `/notify`, `/subscribe`, `/unsubscribe`, `/health`).

The old Python services are kept in `legacy/` for reference only; they are not built.

## Configuration

| Variable | Default | |
|---|---|---|
| `APP_URL` | `http://localhost:8080` | Public URL of the console. `https://` in production. |
| `DB_KEY` | — | 64 hex chars, SQLCipher key. Required. Back it up. |
| `SECRET_KEY` | — | ≥ 32 chars. Signs admin tokens and keys client password hashes. Required. |
| `ROOT_USERNAME` | — | Root admin. Required. |
| `TRUST_PROXY` | `true` | Read the client IP from `X-Real-IP` / `X-Forwarded-For`. |
| `HOST_PORT` | `8080` | Port published on `127.0.0.1`. |
| `ALLOWED_ORIGINS` | family-group + Vite dev | Comma-separated browser origins for the public endpoints, or `*` for any. |
| `RFID_USERS`, `FCM_USERS` | — | One-time import of legacy credentials (only while no client exists). |

## Traefik

Copy `compose.override.example.yml` to `compose.override.yml` and set the host. WebSocket
upgrades pass through Traefik without extra labels.

## Reverse proxy (nginx)

```nginx
location / {
  proxy_pass http://127.0.0.1:8080;
  proxy_http_version 1.1;
  proxy_set_header Upgrade           $http_upgrade;
  proxy_set_header Connection        $connection_upgrade;
  proxy_set_header Host              $http_host;
  proxy_set_header X-Real-IP         $remote_addr;
  proxy_set_header X-Forwarded-For   $proxy_add_x_forwarded_for;
  proxy_set_header X-Forwarded-Proto https;
  proxy_read_timeout 1h;
}
```

`Upgrade`/`Connection` are required for `/ws`; `X-Real-IP` keeps rate limiting per client.

## Development

```bash
cd web && npm install && npm run dev        # proxies /api, /ws and the public routes to :8080
cd web && npm run build                     # into server/dist, embedded in the binary
cd server && DB_PATH=./dev.db DB_KEY=$(openssl rand -hex 32) SECRET_KEY=$(openssl rand -hex 32) \
  ROOT_USERNAME=admin APP_URL=http://localhost:5173 cargo run
```

## License

[MIT](LICENSE)
