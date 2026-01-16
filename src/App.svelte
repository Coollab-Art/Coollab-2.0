<script lang="ts">
   import * as Resizable from '$lib/components/ui/resizable'
   import MessageConsole from './MessageConsole/MessageConsole.svelte'
   import NodesMenu from './NodesMenu/NodesMenu.svelte'
   import { listen, emit, type Event } from '@tauri-apps/api/event'
   import Blackboard from './Variables/Blackboard.svelte'
   import { onDestroy } from 'svelte'
   import { initMessageConsoleState } from './MessageConsole/MessageConsoleState.svelte'
   import Preview from './Preview.svelte'

   initMessageConsoleState()

   let variables = $state({})
   const setVariable = (id, data) => {
      console.log('data', data)
      emit('set_variable', { id, variable: { ...variables[id], data } })
   }
   const unlisten = await listen('set_variable', (event: Event<any>) => {
      // variables[event.payload.id].data = event.payload.data
      console.log(event.payload)
      variables = {
         ...variables,
         [event.payload.id]: event.payload.variable,
      }
      console.log(variables)
   })
   onDestroy(() => {
      unlisten()
   })

   emit('frontend_ready')
</script>

<main
   class="flex min-h-screen items-center justify-center bg-transparent p-4 select-none"
>
   <Resizable.PaneGroup direction="horizontal">
      <Resizable.Pane defaultSize={50}>
         <NodesMenu />
      </Resizable.Pane>
      <Resizable.Handle />
      <Resizable.Pane defaultSize={50}>
         <Resizable.PaneGroup direction="vertical">
            <Resizable.Pane>
               <MessageConsole />
            </Resizable.Pane>
            <Resizable.Handle />
            <Resizable.Pane>
               <Blackboard {variables} {setVariable} />
            </Resizable.Pane>
            <Resizable.Handle />
            <Resizable.Pane>
               <Preview />
            </Resizable.Pane>
         </Resizable.PaneGroup>
      </Resizable.Pane>
   </Resizable.PaneGroup>
</main>
