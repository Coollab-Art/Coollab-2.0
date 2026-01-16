<script lang="ts">
   import { listen, type Event } from '@tauri-apps/api/event'
   import { getMessageConsoleState } from './MessageConsoleState.svelte'
   import { onDestroy } from 'svelte'

   const messageConsoleState = getMessageConsoleState()
   const unlisten = await listen('log_message', (event: Event<any>) => {
      messageConsoleState.add_message(event.payload)
      console.log($state.snapshot(messageConsoleState.messages))
   })
   onDestroy(() => {
      unlisten()
   })
</script>

<div>
   {#each messageConsoleState.messages as message}
      <div><b>{message.title}</b> {message.content}</div>
   {/each}
</div>
