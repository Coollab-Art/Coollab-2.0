<script>
   let { value = $bindable(), ...props } = $props()
</script>

<input
   type="color"
   bind:value={() => value.sRGB, (v) => (value = { sRGB: v })}
   {...props}
/>
