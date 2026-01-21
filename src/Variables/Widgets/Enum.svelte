<script>
   import * as Select from '$lib/components/ui/select/index'

   let { value = $bindable(), metadata, ...props } = $props()
   const triggerContent = $derived(
      metadata.possible_values[value]?.as_string ?? '---',
   )
</script>

<div {...props}>
   <Select.Root type="single" bind:value>
      <Select.Trigger class="w-45">
         {triggerContent}
      </Select.Trigger>
      <Select.Content>
         <Select.Group>
            {#each metadata.possible_values as possible_value, index (index)}
               <Select.Item value={index} label={possible_value.as_string}>
                  {possible_value.as_string}
               </Select.Item>
            {/each}
         </Select.Group>
      </Select.Content>
   </Select.Root>
</div>
