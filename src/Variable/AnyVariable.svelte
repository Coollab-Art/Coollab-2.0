<script>
  import Float from "../Variable/Float.svelte"
  import Boolean from "../Variable/Boolean.svelte"
  import Color from "../Variable/Color.svelte"

  let { type, value = $bindable(), ...props } = $props()
</script>

{#if type === "Boolean"}
  <Boolean bind:value {...props} />
{:else if type === "Float"}
  <Float bind:value {...props} />
{:else if type === "Color"}
  <Color bind:value {...props} />
{/if}
