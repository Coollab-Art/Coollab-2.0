<script>
  let { value = $bindable(), metadata, ...props } = $props()
</script>

<div class="container">
  <div>
    {value.toFixed(2)}
  </div>
  <!-- <input
    type="range"
    min={metadata.min}
    max={metadata.max}
    step="0.0000001"
    bind:value
    {...props}
  /> -->
  <input type="range" step="0.0000001" bind:value {...props} />
</div>

<style>
  .container {
    display: flex;
    align-items: center;
  }
</style>
