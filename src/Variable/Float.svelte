<script>
  let { value = $bindable(), ...props } = $props()
</script>

<div class="container">
  <div>
    {value}
  </div>
  <input type="range" bind:value {...props} />
</div>

<style>
  .container {
    display: flex;
    align-items: center;
  }
</style>
