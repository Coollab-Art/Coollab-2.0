<script lang="ts">
   import { listen, type Event } from '@tauri-apps/api/event'
   import { getMessageConsoleState } from './MessageConsoleState.svelte'
   import { onDestroy } from 'svelte'

   const messageConsoleState = getMessageConsoleState()
   const unlisten = await listen('log_message', (event: Event<any>) => {
      // TODO move all the "listen" calls to the root App.svelte
      messageConsoleState.add_message(event.payload)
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
