<script lang="ts">
   import { getMessageConsoleState } from './MessageConsoleState.svelte'

   const messageConsoleState = getMessageConsoleState()
</script>

<div>
   {#each messageConsoleState.messages as message}
      <div><b>{message.title}</b> {message.content}</div>
   {/each}
</div>
