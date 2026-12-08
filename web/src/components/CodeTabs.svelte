<script>
  import Code from './Code.svelte'
  let { tabs } = $props() // [[label, code, note?], ...]
  let i = $state(0)
</script>

<div class="stack" style="gap:6px">
  <div class="seg" role="tablist" style="justify-self:start;flex-wrap:wrap">
    {#each tabs as [label], k}<button role="tab" aria-selected={i === k} class:on={i === k} onclick={() => (i = k)}>{label}</button>{/each}
  </div>
  {#if tabs[i][2]}<div class="small muted">{tabs[i][2]}</div>{/if}
  <Code code={tabs[i][1]} />
</div>
