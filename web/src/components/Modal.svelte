<script module>
  const stack = []
</script>

<script>
  import { onMount } from 'svelte'
  let { title, onclose, narrow = false, children, footer } = $props()
  const id = Symbol()
  onMount(() => {
    stack.push(id)
    return () => stack.splice(stack.indexOf(id), 1)
  })
  // Only the top-most dialog reacts to Escape.
  const onkey = (e) => e.key === 'Escape' && stack.at(-1) === id && onclose?.()
</script>

<svelte:window onkeydown={onkey} />
<div class="backdrop" role="presentation" onmousedown={(e) => e.target === e.currentTarget && onclose?.()}>
  <div class="modal" class:narrow role="dialog" aria-modal="true" aria-label={title}>
    <header>
      <h3 class="grow">{title}</h3>
      {#if onclose}<button class="btn icon" onclick={onclose} aria-label="Close">✕</button>{/if}
    </header>
    <div class="body">{@render children()}</div>
    {#if footer}<footer>{@render footer()}</footer>{/if}
  </div>
</div>
