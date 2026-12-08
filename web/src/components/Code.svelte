<script>
  import { copyText } from '../lib/store.svelte.js'
  let { code, title = '' } = $props()
</script>

<div class="stack" style="gap:4px">
  <div class="row small">{#if title}<b class="grow">{title}</b>{:else}<span class="grow"></span>{/if}<button class="btn sm" onclick={() => copyText(code)}>Copy</button></div>
  <pre class="code">{code}</pre>
</div>
