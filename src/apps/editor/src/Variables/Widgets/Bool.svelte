<script>
   let { value = $bindable(), ...props } = $props()
</script>

<input type="checkbox" bind:checked={value} {...props} />
