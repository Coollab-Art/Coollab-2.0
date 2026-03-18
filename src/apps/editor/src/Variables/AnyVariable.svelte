<script>
   import Bool from './Widgets/Bool.svelte'
   import Float from './Widgets/Float.svelte'
   import Enum from './Widgets/Enum.svelte'
   import Color from './Widgets/Color.svelte'
   import Vec2 from './Widgets/Vec2.svelte'

   let { type, value = $bindable(), ...props } = $props()
</script>

{#if type === 'Bool'}
   <Bool bind:value {...props} />
{:else if type === 'Float'}
   <Float bind:value {...props} />
{:else if type === 'Enum'}
   <Enum bind:value {...props} />
{:else if type === 'Color'}
   <Color bind:value {...props} />
{:else if type === 'Vec2'}
   <Vec2 bind:value {...props} />
{:else}
   {console.error('Unknown variable type:', type)}
   ERROR ERROR ERROR ERROR ERROR ERROR ERROR ERROR ERROR ERROR ERROR ERROR ERROR
{/if}
