<script>
  import Code from './Code.svelte'
  const o = location.origin
  const w = o.replace(/^http/, 'ws')
  let tab = $state('ws')
</script>

<div class="page doc">
  <div class="card stack">
    <h2>HTTP &amp; WebSocket API</h2>
    <p>Base URL <code>{o}</code>. Every endpoint below authenticates with a <b>client</b> created in Admin › WebSocket / FCM, using HTTP Basic (<code>Authorization: Basic base64(username:password)</code>). A client may be allowed WebSocket, FCM or both; using a channel it is not allowed returns <code>403</code>.</p>
    <p>Errors are JSON: <code>{'{"detail": "…", "error": "…"}'}</code> (<code>detail</code> keeps old callers of fcm-service working). <code>401</code> bad credentials · <code>403</code> channel not allowed · <code>422</code> invalid body · <code>502</code> Firebase rejected the request.</p>
    <p>Browsers may call these endpoints only from the origins in <code>ALLOWED_ORIGINS</code> (CORS). Servers, Android and curl are unaffected.</p>
  </div>

  <div class="seg" role="tablist" style="justify-self:start">
    <button class:on={tab === 'ws'} onclick={() => (tab = 'ws')}><span class="swatch" style="background:var(--ws)"></span> WebSocket</button>
    <button class:on={tab === 'fcm'} onclick={() => (tab = 'fcm')}><span class="swatch" style="background:var(--fcm)"></span> FCM</button>
    <button class:on={tab === 'both'} onclick={() => (tab = 'both')}>WS + FCM</button>
  </div>

  {#if tab === 'ws'}

  <div class="card stack ws">
    <h3>WS {w}/ws — subscribe and publish</h3>
    <p>First frame authenticates and subscribes to one topic. Within 15 s, or the socket closes.</p>
    <Code code={`→ {"username": "gate-reader", "password": "••••", "subscribe": "rfid"}
← {"message": "Subscribed to topic 'rfid' as gate-reader"}
→ {"topic": "rfid", "message": "E2004700"}          // message: any JSON value
← {"topic": "rfid", "from": "gate-reader", "message": "E2004700"}   // to every subscriber of "rfid", sender included
← {"error": "Message and topic required"}            // bad frame; socket stays open
← {"error": "Invalid credentials"}  then close 1008`} />
    <p>Wire-compatible with the old <code>ws.larus.id</code> rfid-service: existing devices only need their credentials created here.</p>
  </div>

  <div class="card stack ws">
    <h3>POST /publish — send to a WebSocket topic over HTTP</h3>
    <Code code={`POST ${o}/publish
Authorization: Basic …            (client with WebSocket)
Content-Type: application/json

{"topic": "rfid", "message": {"tag": "E2004700"}}

200 {"delivered": 3}               // sockets that received it; 0 if nobody is subscribed`} />
  </div>

  {:else if tab === 'fcm'}
  <div class="card stack fcm">
    <h3>POST /notify — Firebase Cloud Messaging push</h3>
    <Code code={`POST ${o}/notify
Authorization: Basic …            (client with FCM)
Content-Type: application/json

{
  "topic": "group-123",            // or "token": "<device token>" — exactly one
  "kind": "message",               // "message" (default) or "call"
  "title": "New message",          // required for message, refused for call
  "body": "Open the app to read it",
  "data": {"groupId": "123"}       // optional, string values; "kind" is added automatically
}

200 {"message_id": "projects/<id>/messages/<n>"}`} />
    <p><b>message</b>: real notification payload, high priority, 1-hour TTL, <code>Urgency: high</code> for iOS web push, notification tag <code>group:&lt;groupId&gt;</code>.</p>
    <p><b>call</b>: data-only (so the app's own code wakes up to ring), 45-second TTL.</p>
    <p>The push goes through the client's Firebase project, or the default project when none is set.</p>
  </div>

  <div class="card stack fcm">
    <h3>POST /subscribe · POST /unsubscribe — FCM topics for web tokens</h3>
    <Code code={`POST ${o}/subscribe
{"token": "<web registration token>", "topic": "group-123"}

200 {"success_count": 1, "failure_count": 0, "errors": []}
200 {"success_count": 0, "failure_count": 1, "errors": ["NOT_FOUND"]}   // dead token: mint a new one`} />
  </div>

  {:else}
  <div class="card stack">
    <h3>POST /send — WebSocket and/or FCM in one request</h3>
    <Code code={`POST ${o}/send
{
  "ws":  {"topic": "alerts", "message": {"text": "Gate 2 offline"}},
  "fcm": {"topic": "alerts", "title": "Gate 2 offline", "body": "Check the reader"}
}

200 {"ws": {"delivered": 2}, "fcm": {"message_id": "…"}}
200 {"ws": {"delivered": 0}, "fcm": {"error": "FCM send failed: …"}}   // each part reports on its own`} />
    <p>Either key may be left out. The client needs every channel it uses.</p>
  </div>

  {/if}

  <div class="card stack">
    <h3>GET /health</h3>
    <Code code={`200 {"status": "ok"}      // no authentication`} />
  </div>
</div>

<style>
  .ws { border-left: 4px solid var(--ws); }
  .fcm { border-left: 4px solid var(--fcm); }
</style>
