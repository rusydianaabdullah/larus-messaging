<script>
  import { onMount } from 'svelte'
  import { api } from '../lib/api.js'
  import { toast, ask, act, fmt, copyText, genPassword } from '../lib/store.svelte.js'
  import Modal from './Modal.svelte'

  let { channel } = $props()
  const label = channel === 'ws' ? 'WebSocket' : 'FCM'
  let clients = $state([])
  let projects = $state([])
  let edit = $state(null)
  let shown = $state(null)

  const load = () => act(async () => ([clients, projects] = await Promise.all([api('GET', '/api/clients'), api('GET', '/api/firebase')])))
  onMount(load)
  const list = $derived(clients.filter((c) => c[channel]))
  const projectName = (id) => projects.find((p) => p.id === id)?.name ?? 'default'

  const open = (c) => (edit = c ? { ...c, password: '' } : { username: '', password: genPassword(), ws: channel === 'ws', fcm: channel === 'fcm', firebaseId: null, enabled: true, note: '' })
  const save = () =>
    act(async () => {
      const { username, password, ws, fcm, firebaseId, enabled, note } = edit
      const body = { password, ws, fcm, firebaseId: firebaseId || null, enabled, note }
      if (edit.id) await api('PUT', `/api/clients/${edit.id}`, body)
      else await api('POST', '/api/clients', { ...body, username })
      if (password) shown = { username, password }
      toast('Saved')
      edit = null
      load()
    })
  const copy = (c, what) =>
    act(async () => {
      if (what === 'user') return copyText(c.username)
      const { password } = await api('GET', `/api/clients/${c.id}/secret`)
      await copyText(what === 'pass' ? password : `${c.username}:${password}`)
    })
  const remove = async (c) =>
    (await ask({ title: 'Delete client?', message: `"${c.username}" can no longer connect. Open sockets are closed now.`, confirmLabel: 'Delete', danger: true })) &&
    act(async () => { await api('DELETE', `/api/clients/${c.id}`); load() })
</script>

<div class="card stack">
  <div class="row">
    <div class="grow">
      <h3>{label} clients</h3>
      <div class="small muted">
        {#if channel === 'ws'}Credentials devices send in their first WebSocket frame (replaces <span class="mono">RFID_USERS</span>).
        {:else}HTTP Basic credentials for <span class="mono">/notify</span>, <span class="mono">/subscribe</span> (replaces <span class="mono">FCM_USERS</span>).{/if}
        A client can have both channels.
      </div>
    </div>
    <button class="btn primary" onclick={() => open()}>Add client</button>
  </div>
  <div style="overflow:auto">
    <table>
      <thead><tr><th>Username</th><th>Channels</th>{#if channel === 'fcm'}<th>Firebase</th>{/if}<th>Status</th><th class="hide-sm">Last used</th><th class="hide-sm">Note</th><th></th></tr></thead>
      <tbody>
        {#each list as c (c.id)}
          <tr onclick={() => open(c)}>
            <td><b>{c.username}</b></td>
            <td>{#if c.ws}<span class="chip">WS</span>{/if} {#if c.fcm}<span class="chip">FCM</span>{/if}</td>
            {#if channel === 'fcm'}<td>{projectName(c.firebaseId)}</td>{/if}
            <td>{#if c.enabled}<span class="ok-text">● enabled</span>{:else}<span class="muted">○ disabled</span>{/if}</td>
            <td class="hide-sm small">{fmt(c.lastUsedAt)}</td>
            <td class="hide-sm small muted">{c.note}</td>
            <td>
              <div class="row" style="flex-wrap:nowrap;gap:4px" role="presentation" onclick={(e) => e.stopPropagation()}>
                <button class="btn sm" title="Copy username" onclick={() => copy(c, 'user')}>User</button>
                <button class="btn sm" title={c.hasSecret ? 'Copy password' : 'Set a new password first to copy it'} disabled={!c.hasSecret} onclick={() => copy(c, 'pass')}>Password</button>
                <button class="btn sm" title="Copy username:password" disabled={!c.hasSecret} onclick={() => copy(c, 'both')}>user:pass</button>
                <button class="btn sm danger" onclick={() => remove(c)}>Delete</button>
              </div>
            </td>
          </tr>
        {:else}
          <tr style="cursor:default"><td colspan="7" class="muted">No {label} clients yet.</td></tr>
        {/each}
      </tbody>
    </table>
  </div>
</div>

{#if edit}
  <Modal title={edit.id ? `Edit ${edit.username}` : 'Add client'} narrow onclose={() => (edit = null)}>
    {#if !edit.id}<label>Username <input bind:value={edit.username} autocapitalize="off" /></label>{/if}
    <label>{edit.id ? 'New password (leave empty to keep)' : 'Password'}
      <div class="row" style="flex-wrap:nowrap"><input class="mono" bind:value={edit.password} autocomplete="off" /><button type="button" class="btn sm" onclick={() => (edit.password = genPassword())}>Generate</button></div>
    </label>
    <div class="row">
      <label class="check"><input type="checkbox" bind:checked={edit.ws} /> WebSocket</label>
      <label class="check"><input type="checkbox" bind:checked={edit.fcm} /> FCM</label>
      <label class="check"><input type="checkbox" bind:checked={edit.enabled} /> Enabled</label>
    </div>
    {#if edit.fcm}
      <label>Firebase project
        <select bind:value={edit.firebaseId}>
          <option value={null}>Default project</option>
          {#each projects as p}<option value={p.id}>{p.name} ({p.projectId})</option>{/each}
        </select>
      </label>
    {/if}
    <label>Note <input bind:value={edit.note} maxlength="200" placeholder="e.g. RFID reader gate 2" /></label>
    {#snippet footer()}
      <button class="btn" onclick={() => (edit = null)}>Cancel</button>
      <button class="btn primary" disabled={(!edit.id && !edit.username) || (!edit.ws && !edit.fcm)} onclick={save}>Save</button>
    {/snippet}
  </Modal>
{/if}

{#if shown}
  <Modal title="Client credentials" narrow onclose={() => (shown = null)}>
    <p class="small muted" style="margin:0">You can copy it again later from the client list.</p>
    <dl class="fields">
      <dt>Username</dt><dd class="row mono" style="flex-wrap:nowrap"><span class="grow">{shown.username}</span><button class="btn sm" onclick={() => copyText(shown.username)}>Copy</button></dd>
      <dt>Password</dt><dd class="row mono" style="flex-wrap:nowrap"><span class="grow">{shown.password}</span><button class="btn sm" onclick={() => copyText(shown.password)}>Copy</button></dd>
    </dl>
    {#snippet footer()}
      <button class="btn" onclick={() => copyText(`${shown.username}:${shown.password}`)}>Copy user:pass</button>
      <button class="btn primary" onclick={() => (shown = null)}>Done</button>
    {/snippet}
  </Modal>
{/if}
