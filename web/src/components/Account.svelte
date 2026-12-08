<script>
  import { onMount } from 'svelte'
  import { app, toast, fmt, act } from '../lib/store.svelte.js'
  import { api } from '../lib/api.js'
  import { applyTheme, getTheme } from '../lib/ui.js'

  let current = $state('')
  let next = $state('')
  let sessions = $state([])
  let audit = $state([])
  let theme = $state(getTheme())

  const load = () => act(async () => ([sessions, audit] = await Promise.all([api('GET', '/api/sessions'), api('GET', '/api/audit')])))
  onMount(load)

  const change = () =>
    act(async () => {
      await api('POST', '/api/me/password', { current, password: next })
      current = next = ''
      toast('Password changed. Other devices were signed out.')
      load()
    })
  const revoke = (id) => act(async () => { await api('DELETE', `/api/sessions/${id}`); load() })
</script>

<div class="page">
  <div class="card row">
    <h3 class="grow">Theme</h3>
    <div class="seg" role="group" aria-label="Theme">
      {#each [['system', 'System'], ['light', 'Light'], ['dark', 'Dark']] as [key, label]}
        <button class:on={theme === key} onclick={() => applyTheme((theme = key))}>{label}</button>
      {/each}
    </div>
  </div>
  <form class="card stack" style="max-width:420px" onsubmit={(e) => { e.preventDefault(); change() }}>
    <h3>Change password</h3>
    <label>Current password <input type="password" bind:value={current} autocomplete="current-password" /></label>
    <label>New password (min 10) <input type="password" bind:value={next} autocomplete="new-password" /></label>
    <div><button class="btn primary" disabled={!current || next.length < 10}>Change password</button></div>
  </form>
  <div class="card stack">
    <h3>Active sessions <span class="small muted">(max 5 devices)</span></h3>
    {#each sessions as s (s.id)}
      <div class="row small" style="border-bottom:1px solid var(--line);padding-bottom:6px">
        <div class="grow">
          <b>{s.device}</b> {#if s.current}<span class="chip">this device</span>{/if} {#if s.remember}<span class="chip">remembered</span>{/if}
          <div class="muted">{s.ip} · last used {fmt(s.lastUsedAt)} · expires {fmt(s.expiresAt)}</div>
        </div>
        {#if !s.current}<button class="btn sm danger" onclick={() => revoke(s.id)}>Sign out</button>{/if}
      </div>
    {/each}
  </div>
  <div class="card stack">
    <h3>Audit log {#if app.user.isRoot}<span class="small muted">(all admins)</span>{/if}</h3>
    <div style="max-height:360px;overflow:auto">
      <table>
        <thead><tr><th>Time</th><th>User</th><th>Action</th><th class="hide-sm">IP</th><th class="hide-sm">Detail</th></tr></thead>
        <tbody>
          {#each audit as a}
            <tr style="cursor:default"><td class="small">{fmt(a.createdAt)}</td><td>{a.username}</td><td>{a.action}</td><td class="hide-sm mono small">{a.ip}</td><td class="hide-sm small muted">{a.detail}</td></tr>
          {/each}
        </tbody>
      </table>
    </div>
  </div>
</div>
