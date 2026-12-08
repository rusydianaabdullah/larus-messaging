# rfid-service

The WebSocket topic bus, kept in Python because Astro cannot host it. Split out
of the main site when that moved to Astro.

| Entrypoint | Port | |
|---|---|---|
| `run_ws:app` | 3000 | `WS /ws` — the topic bus behind `ws.larus.id` |

A subscriber opens the socket, sends `{username, password, subscribe}` to
authenticate and join a topic, then sends `{topic, message}` frames that are
broadcast to every other subscriber of that topic.

Credentials come from `RFID_USERS` (`"user:pass,user2:pass2"`). The service
**refuses to start** when it is unset, so a misconfigured deploy fails loudly at
boot instead of rejecting connections in the wild.

The HTTP API that used to share this image (`main:app` on 3002, serving
`/rfid-topics` and `/rfid-receive-example`) has been removed: both routes only
echoed static or submitted data back, and nothing consumed them.

```bash
pip install -r requirements.txt
RFID_USERS=su:changeme uvicorn run_ws:app --reload --port 3000
```
