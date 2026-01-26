<script>
   import Float from './Float.svelte'
   let { value = $bindable(), metadata, ...props } = $props()
</script>

<div>
   <Float
      bind:value={() => value[0], (v) => (value = [v, value[1]])}
      metadata={{
         min: metadata.min ? metadata.min[0] : null,
         max: metadata.max ? metadata.max[0] : null,
      }}
   />
   <Float
      bind:value={() => value[1], (v) => (value = [value[0], v])}
      metadata={{
         min: metadata.min ? metadata.min[1] : null,
         max: metadata.max ? metadata.max[1] : null,
      }}
   />
</div>
