<script>
  import { onMount } from 'svelte'
  import { api } from '../lib/api.js'
  import { toast, ask, act, fmt, copyText, genPassword } from '../lib/store.svelte.js'

  let users = $state([])
  let username = $state('')
  let password = $state(genPassword())
  const load = () => act(async () => (users = await api('GET', '/api/users')))
  onMount(load)

  const add = () =>
    act(async () => {
      await api('POST', '/api/users', { username: username.trim(), password })
      await copyText(password)
      toast(`Admin "${username}" added. Password copied to clipboard.`)
      username = ''
      password = genPassword()
      load()
    })
  const reset = async (u) => {
    if (!(await ask({ title: 'Reset password?', message: `"${u.username}" gets a new random password and is signed out everywhere.`, confirmLabel: 'Reset' }))) return
    const pw = genPassword()
    act(async () => {
      await api('POST', `/api/users/${u.id}/password`, { password: pw })
      await copyText(pw)
      toast('New password copied to clipboard')
    })
  }
  const remove = async (u) =>
    (await ask({ title: 'Delete admin?', message: `"${u.username}" will lose access to this console.`, confirmLabel: 'Delete', danger: true })) &&
    act(async () => { await api('DELETE', `/api/users/${u.id}`); toast('Admin deleted'); load() })
</script>

<div class="stack" style="max-width:720px">
  <form class="card row" onsubmit={(e) => { e.preventDefault(); add() }}>
    <input class="grow" style="min-width:140px" placeholder="username" bind:value={username} autocapitalize="off" />
    <input class="grow mono" style="min-width:180px" placeholder="password (min 10)" bind:value={password} autocomplete="new-password" />
    <button class="btn primary" disabled={!username || password.length < 10}>Add admin</button>
  </form>
  <div class="card stack" style="gap:6px">
    <h3>Admins <span class="small muted">— only root manages admins</span></h3>
    {#each users as u (u.id)}
      <div class="row">
        <div class="grow"><b>{u.username}</b> {#if u.isRoot}<span class="chip">root</span>{/if} {#if !u.active}<span class="chip">setup pending</span>{/if}<div class="small muted">added {fmt(u.createdAt)}</div></div>
        {#if !u.isRoot}
          <button class="btn sm" onclick={() => reset(u)}>Reset password</button>
          <button class="btn sm danger" onclick={() => remove(u)}>Delete</button>
        {/if}
      </div>
    {/each}
  </div>
</div>
