<script>
  import { onMount } from 'svelte'
  import { api } from '../lib/api.js'
  import { toast, ask, act, fmt } from '../lib/store.svelte.js'
  import Modal from './Modal.svelte'

  let projects = $state([])
  let edit = $state(null)
  const load = () => act(async () => (projects = await api('GET', '/api/firebase')))
  onMount(load)

  const open = (p) => (edit = p ? { id: p.id, name: p.name, json: '', isDefault: p.isDefault } : { name: '', json: '', isDefault: projects.length === 0 })
  async function pickFile(e) {
    const f = e.target.files?.[0]
    if (!f) return
    edit.json = await f.text()
    try { edit.name ||= JSON.parse(edit.json).project_id || '' } catch { /* validated on save */ }
  }
  const save = () =>
    act(async () => {
      const body = { name: edit.name, json: edit.json, isDefault: edit.isDefault }
      if (edit.id) await api('PUT', `/api/firebase/${edit.id}`, body)
      else await api('POST', '/api/firebase', body)
      toast('Saved')
      edit = null
      load()
    })
  const check = (p) => act(async () => { await api('POST', `/api/firebase/${p.id}/check`); toast(`${p.name}: Google accepted the key`) })
  const remove = async (p) =>
    (await ask({ title: 'Delete Firebase project?', message: `"${p.name}" will be removed. ${p.clients} client(s) using it fall back to the default project.`, confirmLabel: 'Delete', danger: true })) &&
    act(async () => { await api('DELETE', `/api/firebase/${p.id}`); load() })
</script>

<div class="card stack">
  <div class="row">
    <div class="grow">
      <h3>Firebase projects</h3>
      <div class="small muted">Service-account keys (Firebase Console › Project settings › Service accounts › Generate new private key). Stored in the encrypted database; the private key is never shown again.</div>
    </div>
    <button class="btn primary" onclick={() => open()}>Add project</button>
  </div>
  <div style="overflow:auto">
    <table>
      <thead><tr><th>Name</th><th>Project ID</th><th class="hide-sm">Service account</th><th>Clients</th><th class="hide-sm">Added</th><th></th></tr></thead>
      <tbody>
        {#each projects as p (p.id)}
          <tr onclick={() => open(p)}>
            <td><b>{p.name}</b> {#if p.isDefault}<span class="chip">default</span>{/if}</td>
            <td class="mono small">{p.projectId}</td>
            <td class="hide-sm small muted">{p.clientEmail}</td>
            <td>{p.clients}</td>
            <td class="hide-sm small">{fmt(p.createdAt)}</td>
            <td class="row" style="flex-wrap:nowrap">
              <button class="btn sm" onclick={(e) => { e.stopPropagation(); check(p) }}>Test key</button>
              <button class="btn sm danger" onclick={(e) => { e.stopPropagation(); remove(p) }}>Delete</button>
            </td>
          </tr>
        {:else}
          <tr style="cursor:default"><td colspan="6" class="muted">No project yet: FCM requests fail until one is added.</td></tr>
        {/each}
      </tbody>
    </table>
  </div>
</div>

{#if edit}
  <Modal title={edit.id ? `Edit ${edit.name}` : 'Add Firebase project'} onclose={() => (edit = null)}>
    <label>Name <input bind:value={edit.name} maxlength="64" /></label>
    <label>Service-account JSON {#if edit.id}(leave empty to keep the current key){/if}
      <input type="file" accept="application/json,.json" onchange={pickFile} />
    </label>
    <textarea class="mono small" rows="8" bind:value={edit.json} placeholder={'{ "type": "service_account", "project_id": "…", … }'}></textarea>
    <label class="check"><input type="checkbox" bind:checked={edit.isDefault} /> Default project (used by clients without a specific project)</label>
    {#snippet footer()}
      <button class="btn" onclick={() => (edit = null)}>Cancel</button>
      <button class="btn primary" disabled={!edit.name || (!edit.id && !edit.json)} onclick={save}>Save</button>
    {/snippet}
  </Modal>
{/if}
