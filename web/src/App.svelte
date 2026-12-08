<script>
  import { onMount } from 'svelte'
  import { app, boot, logout } from './lib/store.svelte.js'
  import Auth from './components/Auth.svelte'
  import Dashboard from './components/Dashboard.svelte'
  import Admin from './components/Admin.svelte'
  import Examples from './components/Examples.svelte'
  import Docs from './components/Docs.svelte'
  import Account from './components/Account.svelte'
  import Confirm from './components/Confirm.svelte'

  const tabs = [['dashboard', 'Dashboard'], ['admin', 'Admin'], ['examples', 'Examples'], ['docs', 'Docs'], ['account', 'Account']]
  let hash = $state(location.hash)
  const tab = $derived(tabs.find(([k]) => hash === `#/${k}`)?.[0] ?? 'dashboard')

  onMount(() => {
    const onHash = () => (hash = location.hash)
    window.addEventListener('hashchange', onHash)
    boot()
    return () => window.removeEventListener('hashchange', onHash)
  })
</script>

{#if app.phase === 'loading'}
  <div style="flex:1;display:grid;place-items:center" class="muted">Loading…</div>
{:else if app.phase === 'login' && tab !== 'docs'}
  <Auth />
{:else}
  <header class="topbar">
    <img src="/icon.svg" alt="" width="26" height="26" />
    <nav class="row" style="gap:2px;flex-wrap:nowrap;overflow-x:auto">
      {#each app.user ? tabs : tabs.filter(([k]) => k === 'docs') as [key, label]}
        <a class="tab" class:active={tab === key} href="#/{key}">{label}</a>
      {/each}
    </nav>
    <span class="grow"></span>
    {#if app.user}
      <span class="small muted hide-sm">{app.user.username}</span>
      <button class="btn sm" onclick={logout}>Sign out</button>
    {:else}
      <a class="btn sm" href="#/">Sign in</a>
    {/if}
  </header>
  <main>
    {#if tab === 'docs'}<Docs />
    {:else if tab === 'admin'}<Admin />
    {:else if tab === 'examples'}<Examples />
    {:else if tab === 'account'}<Account />
    {:else}<Dashboard />{/if}
  </main>
{/if}

<Confirm />
{#if app.toast}<div class="toast {app.toast.kind}">{app.toast.message}</div>{/if}

<style>
  .topbar { display: flex; align-items: center; gap: 10px; padding: 8px 12px; padding-top: calc(8px + env(safe-area-inset-top)); background: var(--panel); border-bottom: 1px solid var(--line); }
  .tab { padding: 6px 10px; border-radius: 6px; color: var(--muted); text-decoration: none; white-space: nowrap; }
  .tab.active { color: var(--text); background: var(--panel2); font-weight: 600; }
  main { flex: 1; min-height: 0; display: flex; flex-direction: column; padding: 0 12px calc(12px + env(safe-area-inset-bottom)); }
</style>
