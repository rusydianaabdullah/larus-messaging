<script>
  import { app, login } from '../lib/store.svelte.js'
  import { publicApi } from '../lib/api.js'

  let mode = $state(app.needsSetup ? 'setup' : 'login')
  let username = $state('')
  let password = $state('')
  let password2 = $state('')
  let remember = $state(false)
  let code = $state('')
  let busy = $state(false)
  let error = $state('')

  async function run(fn) {
    busy = true
    error = ''
    try { await fn() } catch (e) { error = e.message } finally { busy = false }
  }
  const doLogin = () => run(() => login(username.trim(), password, remember))
  const doSetup = () =>
    run(async () => {
      if (password.length < 10) throw new Error('Password must be at least 10 characters')
      if (password !== password2) throw new Error('Passwords do not match')
      await publicApi('POST', '/api/auth/setup', { code, username: username.trim(), password })
      app.needsSetup = false
      await login(username.trim(), password, false)
    })
</script>

<div style="flex:1;display:grid;place-items:center;padding:16px;overflow:auto">
  <form class="card stack" style="width:min(380px,100%)" onsubmit={(e) => { e.preventDefault(); mode === 'login' ? doLogin() : doSetup() }}>
    <div class="row"><img src="/icon.svg" alt="" width="32" height="32" /><h2>Larus Messaging</h2></div>
    {#if mode === 'login'}
      <label>Username <input bind:value={username} autocomplete="username" autocapitalize="off" /></label>
      <label>Password <input type="password" bind:value={password} autocomplete="current-password" /></label>
      <label class="check"><input type="checkbox" bind:checked={remember} /> Keep me signed in for 3 days</label>
      {#if error}<div class="error">{error}</div>{/if}
      <button class="btn primary" disabled={busy || !username || !password}>{busy ? 'Signing in…' : 'Sign in'}</button>
      <div class="row small">
        {#if app.needsSetup}<a href="#setup" onclick={(e) => { e.preventDefault(); mode = 'setup' }}>First-time setup</a>{/if}
        <span class="grow"></span><a href="#/docs">API documentation</a>
      </div>
    {:else}
      <p class="small muted">Set the root admin password. The setup code is printed in the server logs (<span class="mono">docker compose logs messaging</span>).</p>
      <label>Root username (from .env) <input bind:value={username} autocapitalize="off" /></label>
      <label>Setup code <input bind:value={code} class="mono" autocapitalize="characters" /></label>
      <label>New password (min 10) <input type="password" bind:value={password} autocomplete="new-password" /></label>
      <label>Repeat password <input type="password" bind:value={password2} autocomplete="new-password" /></label>
      {#if error}<div class="error">{error}</div>{/if}
      <button class="btn primary" disabled={busy || !username || !code || !password}>{busy ? 'Saving…' : 'Finish setup'}</button>
      <a class="small" href="#login" onclick={(e) => { e.preventDefault(); mode = 'login' }}>Back to sign in</a>
    {/if}
  </form>
</div>
