<script lang="ts">
   import { onMount, onDestroy } from 'svelte'
   import { invoke } from '@tauri-apps/api/core'

   let previewEl: HTMLDivElement
   let resizeObserver: ResizeObserver

   onMount(() => {
      resizeObserver = new ResizeObserver((entries) => {
         for (let entry of entries) {
            const rect = entry.contentRect
            invoke('preview_rect_changed', {
               x: previewEl.getBoundingClientRect().x,
               y: previewEl.getBoundingClientRect().y,
               w: rect.width,
               h: rect.height,
            })
         }
      })
      resizeObserver.observe(previewEl)
   })

   onDestroy(() => {
      resizeObserver.disconnect()
   })
</script>

<div bind:this={previewEl} class="h-full w-full"></div>
