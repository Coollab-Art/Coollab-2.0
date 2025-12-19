<script>
  import Float from "./Widgets/Float.svelte"
  import Boolean from "./Widgets/Boolean.svelte"
  import Color from "./Widgets/Color.svelte"

  let { type, value = $bindable(), ...props } = $props()
</script>

{#if type === "Boolean"}
  <Boolean bind:value {...props} />
{:else if type === "Float"}
  <Float bind:value {...props} />
{:else if type === "Color"}
  <Color bind:value {...props} />
{:else}
  {console.error("Unknown variable type:", type)}
  ERROR ERROR ERROR ERROR ERROR ERROR ERROR ERROR ERROR ERROR ERROR ERROR ERROR
{/if}
