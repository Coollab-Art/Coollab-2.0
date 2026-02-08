<script>
   let { value = $bindable(), metadata, ...props } = $props()
</script>

<div class="container" {...props}>
   <div class="font-mono">
      {value.toFixed(2)}
   </div>
   <input
      type="range"
      min={metadata.min || 0}
      max={metadata.max || 1}
      step="0.0000001"
      bind:value
   />
</div>

<style>
   .container {
      display: flex;
      align-items: center;
   }
</style>
