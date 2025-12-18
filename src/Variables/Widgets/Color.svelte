<script>
  let { value = $bindable(), ...props } = $props()
</script>

<input type="color" bind:value {...props} />
