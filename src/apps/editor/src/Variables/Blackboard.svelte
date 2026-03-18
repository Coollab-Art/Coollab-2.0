<script>
   import AnyVariable from '../Variables/AnyVariable.svelte'
   const { variables, setVariable } = $props()
</script>

<div class="blackboard">
   {#each Object.entries(variables) as [varKey, varValue]}
      <label for={varKey} class="cell">
         {varValue.name}
      </label>
      <AnyVariable
         type={varValue.type}
         class="cell"
         id={varKey}
         bind:value={() => varValue.data, (v) => setVariable(varKey, v)}
         metadata={varValue.metadata}
      />
   {/each}
</div>

<style>
   .blackboard {
      display: grid;
      grid-template-columns: auto 1fr;
   }

   .cell {
      border: 1px solid black; /* visible border for each cell */
      box-sizing: border-box; /* ensures border doesn't add extra size */
   }
</style>
