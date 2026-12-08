<script>
  import { onMount, onDestroy } from 'svelte'
  import { api } from '../lib/api.js'
  import { act, toast } from '../lib/store.svelte.js'
  import CodeTabs from './CodeTabs.svelte'

  const origin = location.origin
  const wsUrl = origin.replace(/^http/, 'ws') + '/ws'

  // ---- live WebSocket tester ----
  let user = $state('')
  let pass = $state('')
  let topic = $state('test')
  let outTopic = $state('test')
  let outMsg = $state('hello')
  let socket = $state(null)
  let log = $state([])
  const add = (dir, text) => (log = [{ t: new Date().toLocaleTimeString(), dir, text }, ...log].slice(0, 200))

  function connect() {
    const s = new WebSocket(wsUrl)
    s.onopen = () => { add('→', 'auth + subscribe'); s.send(JSON.stringify({ username: user, password: pass, subscribe: topic })) }
    s.onmessage = (e) => add('←', e.data)
    s.onclose = (e) => { add('×', `closed ${e.code} ${e.reason}`); socket = null }
    s.onerror = () => add('!', 'socket error')
    socket = s
  }
  const send = () => { const f = { topic: outTopic, message: outMsg }; socket.send(JSON.stringify(f)); add('→', JSON.stringify(f)) }
  onDestroy(() => socket?.close())

  // ---- FCM test push (uses your admin session, not client credentials) ----
  let projects = $state([])
  let fcm = $state({ firebaseId: null, target: 'topic', to: '', kind: 'message', title: 'Hello', body: 'Test from Larus Messaging', data: '{}' })
  onMount(() => act(async () => (projects = await api('GET', '/api/firebase'))))
  const push = () =>
    act(async () => {
      const notify = { [fcm.target]: fcm.to, kind: fcm.kind, data: JSON.parse(fcm.data || '{}') }
      if (fcm.kind === 'message') Object.assign(notify, { title: fcm.title, body: fcm.body })
      const r = await api('POST', '/api/test/notify', { firebaseId: fcm.firebaseId, notify })
      toast(`Sent: ${r.message_id}`)
    })

  const wsTabs = [
    ['Browser / Node', `const ws = new WebSocket('${wsUrl}')
ws.onopen = () => ws.send(JSON.stringify({ username: 'gate-reader', password: '••••', subscribe: 'rfid' }))
ws.onmessage = (e) => {
  const m = JSON.parse(e.data)
  if (m.error) return console.error(m.error)
  if (m.topic) console.log(m.from, 'on', m.topic, ':', m.message)   // a broadcast
}
// publish to any topic on the same socket:
ws.send(JSON.stringify({ topic: 'rfid', message: { tag: 'E2004700', gate: 2 } }))`],
    ['Python', `import asyncio, json, websockets

async def main():
    async with websockets.connect("${wsUrl}") as ws:
        await ws.send(json.dumps({"username": "gate-reader", "password": "••••", "subscribe": "rfid"}))
        print(await ws.recv())                      # {"message": "Subscribed to topic 'rfid' as gate-reader"}
        await ws.send(json.dumps({"topic": "rfid", "message": "E2004700"}))
        async for raw in ws:
            print(json.loads(raw))

asyncio.run(main())`],
    ['Android (Kotlin)', `val client = OkHttpClient.Builder().pingInterval(30, TimeUnit.SECONDS).build()
val ws = client.newWebSocket(Request.Builder().url("${wsUrl}").build(), object : WebSocketListener() {
    override fun onOpen(ws: WebSocket, response: Response) {
        ws.send(JSONObject(mapOf("username" to "gate-reader", "password" to "••••", "subscribe" to "rfid")).toString())
    }
    override fun onMessage(ws: WebSocket, text: String) { Log.d("ws", text) }
})`],
    ['curl (HTTP publish)', `curl -u gate-reader:•••• -H 'Content-Type: application/json' \\
  -d '{"topic":"rfid","message":{"tag":"E2004700"}}' ${origin}/publish`, 'Publish to a WebSocket topic without opening a socket.'],
  ]
  const fcmTabs = [
    ['curl', `curl -u family-app:•••• -H 'Content-Type: application/json' \\
  -d '{"topic":"group-123","title":"New message","body":"Open the app to read it","data":{"groupId":"123"}}' \\
  ${origin}/notify`],
    ['Browser PWA', `const token = await getToken(messaging, { vapidKey })      // firebase/messaging
await fetch('${origin}/subscribe', {
  method: 'POST',
  headers: { Authorization: 'Basic ' + btoa('family-app:••••'), 'Content-Type': 'application/json' },
  body: JSON.stringify({ token, topic: 'group-123' }),
})`, 'Subscribe a web registration token to a topic.'],
    ['Android (Kotlin)', `val body = JSONObject(mapOf("topic" to "group-123", "kind" to "call",
    "data" to JSONObject(mapOf("groupId" to "123", "callId" to callId)))).toString()
val conn = URL("${origin}/notify").openConnection() as HttpURLConnection
conn.requestMethod = "POST"; conn.doOutput = true
conn.setRequestProperty("Content-Type", "application/json")
conn.setRequestProperty("Authorization", "Basic " + Base64.encodeToString("family-app:••••".toByteArray(), Base64.NO_WRAP))
conn.outputStream.use { it.write(body.toByteArray()) }`, 'Incoming call: data-only push.'],
    ['Python', `import requests

r = requests.post("${origin}/notify", auth=("family-app", "••••"), json={
    "topic": "group-123", "title": "New message", "body": "Open the app to read it",
})
print(r.status_code, r.json())`],
    ['WS + FCM (/send)', `curl -u ops:•••• -H 'Content-Type: application/json' -d '{
  "ws":  {"topic": "alerts", "message": {"level": "high", "text": "Gate 2 offline"}},
  "fcm": {"topic": "alerts", "title": "Gate 2 offline", "body": "Check the reader"}
}' ${origin}/send`, 'Both channels in one request; the client needs both.'],
  ]
</script>

<div class="page">
  <div class="grid2">
    <div class="card stack" style="align-content:start">
      <h3><span class="chip" style="border-color:var(--ws);color:var(--ws)">WS</span> WebSocket</h3>
      <h4 style="margin:0">Live tester</h4>
      <div class="small muted">Connects to <span class="mono">{wsUrl}</span> with a WebSocket client's credentials.</div>
      <div class="row" style="flex-wrap:nowrap">
        <input placeholder="client username" bind:value={user} autocapitalize="off" />
        <input type="password" placeholder="password" bind:value={pass} autocomplete="off" />
        <input placeholder="subscribe topic" bind:value={topic} />
      </div>
      <div class="row">
        {#if socket}<button class="btn" onclick={() => socket.close()}>Disconnect</button>{:else}<button class="btn primary" disabled={!user || !pass || !topic} onclick={connect}>Connect</button>{/if}
        <span class="small {socket ? 'ok-text' : 'muted'}">{socket ? '● connected' : '○ disconnected'}</span>
      </div>
      <div class="row" style="flex-wrap:nowrap">
        <input style="max-width:120px" placeholder="topic" bind:value={outTopic} />
        <input placeholder="message" bind:value={outMsg} />
        <button class="btn" disabled={!socket || !outTopic || !outMsg} onclick={send}>Send</button>
      </div>
      <pre class="code" style="height:200px">{#each log as l}{l.t} {l.dir} {l.text}{'\n'}{/each}</pre>
      <h4 style="margin:0">Code</h4>
      <CodeTabs tabs={wsTabs} />
    </div>

    <div class="card stack" style="align-content:start">
    <form class="stack" onsubmit={(e) => { e.preventDefault(); push() }}>
      <h3><span class="chip" style="border-color:var(--fcm);color:var(--fcm)">FCM</span> Firebase Cloud Messaging</h3>
      <h4 style="margin:0">Test push</h4>
      <div class="small muted">Sent with your admin session. Shows up on the dashboard as <span class="mono">admin:&lt;you&gt;</span>.</div>
      <label>Firebase project
        <select bind:value={fcm.firebaseId}><option value={null}>Default project</option>{#each projects as p}<option value={p.id}>{p.name}</option>{/each}</select>
      </label>
      <div class="row" style="flex-wrap:nowrap">
        <select style="max-width:110px" bind:value={fcm.target}><option value="topic">topic</option><option value="token">token</option></select>
        <input placeholder={fcm.target === 'topic' ? 'group-123' : 'device registration token'} bind:value={fcm.to} />
      </div>
      <div class="seg" style="justify-self:start">{#each ['message', 'call'] as k}<button type="button" class:on={fcm.kind === k} onclick={() => (fcm.kind = k)}>{k}</button>{/each}</div>
      {#if fcm.kind === 'message'}
        <input placeholder="title" bind:value={fcm.title} />
        <input placeholder="body" bind:value={fcm.body} />
      {/if}
      <label>data (JSON object of strings) <input class="mono" bind:value={fcm.data} /></label>
      <div><button class="btn primary" disabled={!fcm.to}>Send push</button></div>
    </form>
      <h4 style="margin:0">Code</h4>
      <CodeTabs tabs={fcmTabs} />
    </div>
  </div>
</div>
