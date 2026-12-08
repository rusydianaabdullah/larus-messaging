<script>
  import { tick } from 'svelte'
  import Modal from './Modal.svelte'
  import { app } from '../lib/store.svelte.js'
  const c = $derived(app.confirm)
  let yes = $state()

  // Default button is "yes": focus it on open so Space/Enter confirms, Esc cancels.
  $effect(() => {
    if (c) tick().then(() => yes?.focus())
  })
</script>

{#if c}
  <Modal title={c.title} narrow onclose={() => c.resolve(false)}>
    <p style="margin:0;white-space:pre-wrap">{c.message}</p>
    {#snippet footer()}
      <span class="small muted grow hide-sm">Space / Enter to confirm · Esc to cancel</span>
      <button class="btn" onclick={() => c.resolve(false)}>Cancel</button>
      <button bind:this={yes} class="btn {c.danger ? 'danger solid' : 'primary'}" onclick={() => c.resolve(true)}>{c.confirmLabel || 'Confirm'}</button>
    {/snippet}
  </Modal>
{/if}
