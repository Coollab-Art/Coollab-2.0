<script lang="ts">
   import * as Resizable from '$lib/components/ui/resizable'
   import MessageConsole from './MessageConsole/MessageConsole.svelte'
   import NodesMenu from './NodesMenu/NodesMenu.svelte'
   import Blackboard from './Variables/Blackboard.svelte'
   import Preview from './Preview.svelte'
   import { listen, emit, type Event } from '@tauri-apps/api/event'
   import { onDestroy } from 'svelte'
   import { initMessageConsoleState } from './MessageConsole/MessageConsoleState.svelte'

   initMessageConsoleState()

   let variables = $state({})
   const setVariable = (id, data) => {
      emit('set_variable', { id, variable: { ...variables[id], data } })
   }

   const unlisten = await listen('set_variable', (event: Event<any>) => {
      variables = {
         ...variables,
         [event.payload.id]: event.payload.variable,
      }
   })

   onDestroy(() => {
      unlisten()
   })

   emit('frontend_ready')
</script>

<main class="flex h-full w-full overflow-hidden">
   <!-- Horizontal split -->
   <Resizable.PaneGroup class="h-full flex-1" direction="horizontal">
      <!-- Left Pane -->
      <Resizable.Pane defaultSize={50}>
         <div class="flex h-full flex-col overflow-auto">
            <NodesMenu />
         </div>
      </Resizable.Pane>

      <Resizable.Handle />

      <!-- Right Pane (vertical split) -->
      <Resizable.Pane defaultSize={50}>
         <Resizable.PaneGroup class="h-full flex-1" direction="vertical">
            <!-- Top pane -->
            <Resizable.Pane defaultSize={10}>
               <div class="flex h-full flex-col overflow-auto">
                  <MessageConsole />
               </div>
            </Resizable.Pane>

            <Resizable.Handle />

            <!-- Middle pane -->
            <Resizable.Pane defaultSize={40}>
               <div class="overflow-auto4 flex h-full flex-col">
                  <Blackboard {variables} {setVariable} />
               </div>
            </Resizable.Pane>

            <Resizable.Handle />

            <!-- Bottom pane -->
            <Resizable.Pane defaultSize={50}>
               <div class="flex h-full flex-col overflow-auto">
                  <Preview />
               </div>
            </Resizable.Pane>
         </Resizable.PaneGroup>
      </Resizable.Pane>
   </Resizable.PaneGroup>
</main>

<style>
   /* Ensure the page itself never scrolls */
   html,
   body,
   #app {
      height: 100%;
      width: 100%;
      margin: 0;
      overflow: hidden !important;
   }
</style>
