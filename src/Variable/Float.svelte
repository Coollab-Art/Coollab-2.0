<script>
  let { value = $bindable() } = $props()
</script>

<input type="range" bind:value />
<div>
  {value}
</div>
