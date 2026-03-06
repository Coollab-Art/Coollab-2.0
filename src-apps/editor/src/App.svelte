<script lang="ts">
   import * as Resizable from '$lib/components/ui/resizable'
   import MessageConsole from './MessageConsole/MessageConsole.svelte'
   import NodesMenu from './NodesMenu/NodesMenu.svelte'
   import { Toaster } from '$lib/components/ui/sonner/index.js'
   import Blackboard from './Variables/Blackboard.svelte'
   import Preview from './Preview.svelte'
   import { invoke } from '@tauri-apps/api/core'
   import { toast } from 'svelte-sonner'
   import { listen, emit, type Event } from '@tauri-apps/api/event'
   import { onDestroy } from 'svelte'
   import { initMessageConsoleState } from './MessageConsole/MessageConsoleState.svelte'
   import {
      getNodesLibraryState,
      initNodesLibraryState,
   } from './NodesMenu/NodesLibraryState.svelte'

   initMessageConsoleState()
   initNodesLibraryState()
   const nodesLibraryState = getNodesLibraryState()

   let variables = $state({}) // TODO move into a proper State // TODO rename as Blackboard
   const setVariable = (id, data) => {
      emit('set_variable', { id, variable: { ...variables[id], data } })
   }

   const export_image = () => {
      invoke('export_image', {
         width: 500,
         height: 500,
         path: 'C:/Users/fouch/Downloads/test.png',
      })
   }
   const export_all_nodes_thumbnails = () => {
      invoke('export_all_nodes_thumbnails')
   }

   const unlisten = await listen('set_variable', (event: Event<any>) => {
      variables = {
         ...variables,
         [event.payload.id]: event.payload.variable,
      }
   })
   const unlisten2 = await listen('init_blackboard', (event: Event<any>) => {
      variables = event.payload.variables
   })
   const unlisten3 = await listen('init_nodes_library', (event: Event<any>) => {
      nodesLibraryState.library = event.payload
   })
   const unlisten4 = await listen('log_message', (event: Event<any>) => {
      if (event.payload.level === 'Error') {
         toast.error(event.payload.short_message)
      } else {
         toast(event.payload.short_message)
      }
   })

   onDestroy(() => {
      unlisten()
      unlisten2()
      unlisten3()
      unlisten4()
   })

   invoke('on_frontend_ready') // Must be done last, once we are listening to all the events
</script>

<main class="dark flex h-full w-full overflow-hidden">
   <Toaster />
   <!-- Horizontal split -->
   <Resizable.PaneGroup class="h-full flex-1" direction="horizontal">
      <!-- Left Pane -->
      <Resizable.Pane defaultSize={50} class="bg-background">
         <button onclick={export_image}>Export</button>
         <button onclick={export_all_nodes_thumbnails}>Export All</button>
         <div class="flex h-full flex-col overflow-auto">
            <NodesMenu />
         </div>
      </Resizable.Pane>

      <Resizable.Handle />

      <!-- Right Pane (vertical split) -->
      <Resizable.Pane defaultSize={50}>
         <Resizable.PaneGroup class="h-full flex-1 " direction="vertical">
            <!-- Top pane -->
            <Resizable.Pane defaultSize={10}>
               <div class="bg-background flex h-full flex-col overflow-auto">
                  <MessageConsole />
               </div>
            </Resizable.Pane>

            <Resizable.Handle />

            <!-- Middle pane -->
            <Resizable.Pane defaultSize={40}>
               <div class="overflow-auto4 bg-background flex h-full flex-col">
                  <Blackboard {variables} {setVariable} />
               </div>
            </Resizable.Pane>

            <Resizable.Handle />

            <!-- Bottom pane -->
            <Resizable.Pane defaultSize={50}>
               <div class="flex h-full flex-col overflow-auto bg-transparent">
                  <Preview />
               </div>
            </Resizable.Pane>
         </Resizable.PaneGroup>
      </Resizable.Pane>
   </Resizable.PaneGroup>
</main>

<style>
   /* Ensure the page never scrolls */
   html,
   body,
   #app {
      height: 100%;
      width: 100%;
      margin: 0;
      overflow: hidden !important;
   }
</style>
