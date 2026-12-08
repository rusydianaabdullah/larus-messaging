# fcm-service

FastAPI service that sends Firebase Cloud Messaging push notifications over
HTTP. Basic-auth protected; credentials come from `FCM_USERS`, same shape as
`RFID_USERS` in `rfid-service/`.

## Endpoint

```
POST /notify
Authorization: Basic <user:pass from FCM_USERS>
Content-Type: application/json

{
  "token": "<device-fcm-token>",   // or "topic": "some-topic" — exactly one
  "kind": "message",                // optional; "message" (default) or "call"
  "title": "Hello",                 // required for "message", refused for "call"
  "body": "Something happened",     // required for "message", refused for "call"
  "data": {"key": "value"}          // optional
}
```

`token` targets a single device; `topic` broadcasts to every device
subscribed to that FCM topic. Provide exactly one.

`kind` picks between the two things this service sends and defaults to the one
it has always sent, so a caller that has never heard of the field keeps its
existing behaviour exactly. See "The two kinds" below for what changes.

For `kind: "message"`, sending a real FCM `notification` payload means the OS
shows a system-tray notification automatically when the recipient app is
backgrounded, and instead hands the message to the app's own code when it's in
the foreground — the app decides whether to show anything itself. No
foreground/background tracking happens on this server.

Whatever `data` is sent arrives with `kind` stamped into it, so a recipient can
route a push without inferring what it is from which other fields happen to be
present.

Response: `{"message_id": "..."}` on success, `502` if FCM rejects the send.

```
POST /subscribe
POST /unsubscribe
Authorization: Basic <user:pass from FCM_USERS>
Content-Type: application/json

{"token": "<device-fcm-token>", "topic": "some-topic"}
```

A web client cannot subscribe its own registration token to a topic the way
the Android SDK can on-device through Play services — that call only exists
server-side, via the Admin SDK used here. So a web client sends its token to
one of these once it has one, instead of calling anything itself. Response:
`{"success_count": 0 | 1, "failure_count": 0 | 1, "errors": [...]}`.
A token FCM refuses comes back as a 200 with `success_count: 0` and the reason in
`errors` — not as an exception — so a client whose registration token has
rotated can tell that apart from a token that simply had nothing to do, and
mint a fresh one instead of retrying a dead one forever.

`GET /health` is unauthenticated and returns `{"status": "ok"}`.

## Configuration

| Env var | |
|---|---|
| `FCM_USERS` | `"user:pass,user2:pass2"` — basic-auth credentials. Required. |
| `GOOGLE_APPLICATION_CREDENTIALS` | Path to the Firebase service-account JSON key, mounted into the container. Required. |
| `FCM_ALLOWED_ORIGINS` | `"https://a.example,https://b.example"` — browser origins allowed to call this service. Optional; defaults to `https://family-group.larus.id` plus the two Vite dev ports. |

Get the service-account key from Firebase Console → Project settings →
Service accounts → Generate new private key.

## Browser callers and CORS

The Android app reaches this service with `HttpURLConnection`, which has no
same-origin policy, so for a long time nothing here needed CORS. The PWA at
`family-group.larus.id` reaches it with `fetch()` from a *different* origin,
sending both an `Authorization` header and a JSON content type — either one on
its own is enough to make the browser send a preflight `OPTIONS` first.

Without `CORSMiddleware` that preflight hit no matching route and was answered
`405 Method Not Allowed`, which the browser treats as "denied": the real request
was never sent at all. The symptom is easy to misread, because nothing errors
anywhere visible —

```
"OPTIONS /notify HTTP/1.1" 405 Method Not Allowed   <- the PWA, blocked
"POST    /notify HTTP/1.1" 200 OK                   <- the Android app, fine
```

— so phone-to-phone push looked healthy while anything involving a browser was
silently dead in both directions: `/notify` never fired (a message sent from a
browser woke nobody) and `/subscribe` never landed (the browser's token never
joined its groups' topics, so nothing could wake the browser either).

`app/cors.py` holds the allowlist. It is an allowlist rather than `*` because
the credential is a shared one carried in a header, and `allow_credentials`
stays `False` because this service authenticates with `Authorization` and never
a cookie.

Anything terminating TLS in front of this service has to let `OPTIONS` through
to the app rather than answering or rejecting it itself, and must not strip the
`Access-Control-*` response headers.

## Delivery on iOS

Browser recipients on iOS are reached through Apple's push service, and Apple
honours the `Urgency` header that FCM relays from `webpush.headers`. The default
is `normal`, which iOS reads as "deliver when convenient" — it will hold the
message while the device is idle or in Low Power Mode, sometimes long enough
that push looks broken. `app/notify.py` sends `Urgency: high`, which is what a
wake-up bell for a live conversation is for. Android never travels this path,
which is the other reason phone-to-phone always looked fine.

The same block sets a one-hour TTL. FCM's default is four weeks, and a
"New message" arriving four weeks late is worse than one that never arrives.
A call push overrides that to 45 seconds; see "The two kinds".

## The two kinds

`family-group` uses this service for two different jobs, and they want opposite
things from FCM. `kind` is how a caller says which one it means.

### `kind: "message"` — the chat doorbell (the default)

Unchanged, and what every caller got before this field existed: a real
`notification` payload, a one-hour TTL, high priority. The reasoning for each is
in "Delivery on iOS" above.

### `kind: "call"` — an incoming call

`family-group` is growing a dialling feature — see
`apk-general/family-group/plan.md`, "Phase 8 — Calling, part one". The ring
itself travels over MQTT as ciphertext, exactly like chat; this service is still
only the doorbell. But the doorbell for a call has to differ in two ways:

- **No `notification` payload, on either transport.** This is the whole point.
  When a `notification` block is present and the Android app is backgrounded,
  the OS draws the tray notification *itself* and `onMessageReceived` never
  runs — so the app never gets the chance to play a ringtone, vibrate, or raise
  a full-screen incoming-call UI. Data-only is what makes the app's own code the
  thing that wakes up. The webpush block is dropped for the same reason: a
  browser that auto-displayed "New message" for an incoming call would be
  showing the wrong thing, and the service worker could not take it back.
- **A 45-second TTL** (`CALL_TTL_SECONDS`) rather than an hour. An hour is right
  for "you have a message" and absurd for "someone is calling you now": a push
  held behind a tunnel would ring a phone an hour after the caller hung up. 45
  seconds is roughly the life of the call offer it accompanies.

Priority needs nothing. `AndroidConfig(priority="high")` and `Urgency: high`
were already set for chat and are already the reason a wake-up gets out of Doze;
that part was right for calls as written.

`title` and `body` are **refused** for a call rather than ignored. A caller that
sets a title is a caller that believes it will be displayed, and it will not be
— better a 422 than someone debugging a notification that never shows the text
they set.

```
POST /notify
{
  "topic": "group-<uuid>",
  "kind": "call",
  "data": {"groupId": "...", "senderId": "...", "callId": "..."}
}
```

Two things worth stating plainly:

- **Nothing identifying goes in the payload, still.** Title and body cross
  Google's servers in the clear, which is why the chat doorbell's are generic.
  A call push carries less, not more — the caller's name is only ever learned by
  decrypting the MQTT offer on the device.
- **A data-only push is not delivered to a force-stopped app.** Neither is
  anything else, including the chat doorbell, so calling does not make this
  worse; it is just the answer to a support question that will be asked.
