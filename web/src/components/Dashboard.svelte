<script>
  import { onMount } from 'svelte'
  import { api } from '../lib/api.js'
  import { fmt } from '../lib/store.svelte.js'

  let range = $state('24h')
  let s = $state(null)
  let error = $state('')
  let hover = $state(null)
  let showTable = $state(false)

  async function load() {
    try { s = await api('GET', `/api/stats?range=${range}`); error = '' } catch (e) { error = e.message }
  }
  onMount(() => {
    load()
    const t = setInterval(load, 10000)
    return () => clearInterval(t)
  })

  const sum = (ch, act, key = 'ok') => (s?.totals ?? []).filter((t) => t.channel === ch && (!act || act.includes(t.action))).reduce((a, t) => a + (t[key] || 0), 0)
  const fcmAvg = $derived((s?.totals ?? []).find((t) => t.channel === 'fcm' && t.action === 'notify')?.avgMs ?? 0)

  // One bucket per hour/6h/day, WS and FCM side by side.
  const buckets = $derived.by(() => {
    if (!s) return []
    const out = []
    for (let t = s.since; t <= s.now; t += s.bucket) out.push({ t, ws: 0, fcm: 0, failed: 0 })
    for (const r of s.series) {
      const b = out[Math.round((r.t - s.since) / s.bucket)]
      if (b) { b[r.channel] += r.ok + r.failed; b.failed += r.failed }
    }
    return out
  })
  const W = 720, H = 180, P = 28
  const max = $derived(Math.max(1, ...buckets.map((b) => Math.max(b.ws, b.fcm))))
  const bw = $derived(buckets.length ? (W - P) / buckets.length : 1)
  const y = (v) => H - 18 - (v / max) * (H - 30)
  const label = (t) => (s.bucket >= 86400 ? new Date(t * 1000).toLocaleDateString(undefined, { month: 'short', day: 'numeric' }) : new Date(t * 1000).toLocaleString(undefined, { hour: '2-digit', minute: '2-digit', ...(s.bucket > 3600 ? { day: 'numeric' } : {}) }))
  const bar = (x, v, w) => {
    if (!v) return ''
    const top = y(v), r = Math.min(3, w / 2, H - 18 - top)
    return `M${x},${H - 18}V${top + r}q0,-${r} ${r},-${r}h${w - 2 * r}q${r},0 ${r},${r}V${H - 18}Z`
  }
</script>

<div class="page">
  <div class="row">
    <h2 class="grow">Dashboard</h2>
    <div class="seg" role="group" aria-label="Range">
      {#each ['24h', '7d', '30d'] as r}<button class:on={range === r} onclick={() => { range = r; load() }}>{r}</button>{/each}
    </div>
  </div>
  {#if error}<div class="error">{error}</div>{/if}
  {#if s}
    <div class="kpis">
      <div class="card kpi"><div class="v">{s.live.connections}</div><div class="l">Live WebSocket connections</div></div>
      <div class="card kpi"><div class="v">{sum('ws', ['publish'])}</div><div class="l">WS messages · {range}</div></div>
      <div class="card kpi"><div class="v">{sum('ws', ['connect'])}</div><div class="l">WS connects · {range}</div></div>
      <div class="card kpi"><div class="v">{sum('fcm', ['notify'])}</div><div class="l">FCM pushes sent · {range}</div></div>
      <div class="card kpi"><div class="v" class:bad-text={sum('fcm', null, 'failed') > 0}>{sum('fcm', null, 'failed')}</div><div class="l">FCM failures · {range}</div></div>
      <div class="card kpi"><div class="v">{fcmAvg}<span class="small muted"> ms</span></div><div class="l">Avg FCM latency</div></div>
      <div class="card kpi"><div class="v" class:bad-text={sum('auth', null, 'failed') > 0}>{sum('auth', null, 'failed')}</div><div class="l">Rejected logins · {range}</div></div>
      <div class="card kpi"><div class="v">{s.clients}</div><div class="l">Enabled clients</div></div>
    </div>

    <div class="card stack">
      <div class="row">
        <h3 class="grow">Messages per {s.bucket >= 86400 ? 'day' : s.bucket > 3600 ? '6 hours' : 'hour'}</h3>
        <span class="small row"><span class="swatch" style="background:var(--ws)"></span>WebSocket <span class="swatch" style="background:var(--fcm)"></span>FCM</span>
        <button class="btn sm" onclick={() => (showTable = !showTable)}>{showTable ? 'Chart' : 'Table'}</button>
      </div>
      {#if showTable}
        <div style="max-height:260px;overflow:auto"><table>
          <thead><tr><th>Time</th><th>WebSocket</th><th>FCM</th><th>Failed</th></tr></thead>
          <tbody>{#each buckets as b}<tr style="cursor:default"><td>{label(b.t)}</td><td>{b.ws}</td><td>{b.fcm}</td><td>{b.failed}</td></tr>{/each}</tbody>
        </table></div>
      {:else}
        <div style="position:relative">
          <svg viewBox="0 0 {W} {H}" style="width:100%;height:auto;display:block" role="img" aria-label="Messages over time">
            {#each [0, 0.5, 1] as f}
              <line x1={P} x2={W} y1={y(max * f)} y2={y(max * f)} stroke="var(--grid)" stroke-width="1" />
              <text x={P - 4} y={y(max * f) + 4} text-anchor="end" font-size="10" fill="var(--muted)">{Math.round(max * f)}</text>
            {/each}
            {#each buckets as b, i}
              {@const x = P + i * bw}
              {@const w = Math.max(1, (bw - 4) / 2)}
              <path d={bar(x + 1, b.ws, w)} fill="var(--ws)" />
              <path d={bar(x + 1 + w + 2, b.fcm, w)} fill="var(--fcm)" />
              {#if i % Math.ceil(buckets.length / 6) === 0}<text x={x + bw / 2} y={H - 4} text-anchor="middle" font-size="10" fill="var(--muted)">{label(b.t)}</text>{/if}
              <rect role="presentation" x={x} y="0" width={bw} height={H - 18} fill="transparent" onmouseenter={() => (hover = { b, x: ((x + bw / 2) / W) * 100 })} onmouseleave={() => (hover = null)} />
            {/each}
          </svg>
          {#if hover}
            <div class="card small" style="position:absolute;top:0;left:{hover.x}%;transform:translateX(-50%);padding:6px 10px;pointer-events:none;box-shadow:var(--shadow)">
              <b>{label(hover.b.t)}</b><br /><span class="swatch" style="background:var(--ws)"></span> WebSocket {hover.b.ws}<br /><span class="swatch" style="background:var(--fcm)"></span> FCM {hover.b.fcm}{#if hover.b.failed}<br /><span class="bad-text">failed {hover.b.failed}</span>{/if}
            </div>
          {/if}
        </div>
      {/if}
    </div>

    <div class="grid2">
      <div class="card stack">
        <h3>Top clients</h3>
        <table><thead><tr><th>Client</th><th>Events</th><th>Failed</th></tr></thead>
          <tbody>{#each s.topClients as c}<tr style="cursor:default"><td>{c.client}</td><td>{c.count}</td><td class:bad-text={c.failed}>{c.failed}</td></tr>{:else}<tr><td colspan="3" class="muted">No traffic yet.</td></tr>{/each}</tbody>
        </table>
      </div>
      <div class="card stack">
        <h3>Top topics</h3>
        <table><thead><tr><th>Topic</th><th>Channel</th><th>Events</th></tr></thead>
          <tbody>{#each s.topTopics as t}<tr style="cursor:default"><td>{t.topic}</td><td>{t.channel.toUpperCase()}</td><td>{t.count}</td></tr>{:else}<tr><td colspan="3" class="muted">No traffic yet.</td></tr>{/each}</tbody>
        </table>
      </div>
      <div class="card stack">
        <h3>Live WebSocket topics</h3>
        <table><thead><tr><th>Topic</th><th>Subscribers</th></tr></thead>
          <tbody>{#each s.live.topics as t}<tr style="cursor:default"><td>{t.topic}</td><td>{t.subscribers}</td></tr>{:else}<tr><td colspan="2" class="muted">Nobody connected.</td></tr>{/each}</tbody>
        </table>
      </div>
    </div>

    <div class="card stack">
      <h3>Recent activity <span class="small muted">(refreshes every 10s, kept 30 days)</span></h3>
      <div style="max-height:400px;overflow:auto"><table>
        <thead><tr><th>Time</th><th>Client</th><th>Channel</th><th>Action</th><th>Topic</th><th>Result</th><th class="hide-sm">ms</th><th class="hide-sm">IP</th><th class="hide-sm">Detail</th></tr></thead>
        <tbody>
          {#each s.recent as e}
            <tr style="cursor:default"><td class="small">{fmt(e.ts)}</td><td>{e.client}</td><td>{e.channel.toUpperCase()}</td><td>{e.action}</td><td class="small">{e.topic}</td>
              <td>{#if e.ok}<span class="ok-text">✓ ok</span>{:else}<span class="bad-text">✕ failed</span>{/if}</td>
              <td class="hide-sm small">{e.ms}</td><td class="hide-sm mono small">{e.ip}</td><td class="hide-sm small muted" title={e.detail}>{e.detail}</td></tr>
          {/each}
        </tbody>
      </table></div>
    </div>
  {/if}
</div>
