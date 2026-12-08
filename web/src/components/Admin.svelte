<script>
  import { app } from '../lib/store.svelte.js'
  import Clients from './Clients.svelte'
  import Firebase from './Firebase.svelte'
  import Users from './Users.svelte'
  let sub = $state('ws')
  const subs = $derived([['ws', 'WebSocket'], ['fcm', 'FCM'], ['firebase', 'Firebase projects'], ...(app.user.isRoot ? [['admins', 'Admins']] : [])])
</script>

<div class="page">
  <div class="seg" role="tablist" style="justify-self:start">
    {#each subs as [k, l]}<button class:on={sub === k} onclick={() => (sub = k)}>{l}</button>{/each}
  </div>
  {#if sub === 'ws' || sub === 'fcm'}{#key sub}<Clients channel={sub} />{/key}
  {:else if sub === 'firebase'}<Firebase />
  {:else}<Users />{/if}
</div>
