<script>
   import { invoke } from '@tauri-apps/api/core'
   import { toast } from 'svelte-sonner'
   let { name, source } = $props()
   let loading = $state(false)

   async function selectShader() {
      loading = true
      try {
         await invoke('select_online_node', { shaderName: name, source })
      } catch (e) {
         toast.error(String(e))
      }
      loading = false
   }

   async function copyToLocal(event) {
      event.stopPropagation()
      try {
         await invoke('copy_online_node_to_local', { shaderName: name, source })
         toast.success(`Copied "${name}" to local Nodes folder`)
      } catch (e) {
         toast.error(String(e))
      }
   }
</script>

<div class="online-node" class:loading onclick={selectShader}>
   <span class="source-badge" class:official={source === 'Official'}
      >{source === 'Official' ? 'V' : 'C'}</span
   >
   <div class="name">{name}</div>
   <button class="download-button" onclick={copyToLocal} title="Copy to local Nodes folder">
      ↓
   </button>
</div>

<style>
   .online-node {
      background-color: var(--color-bright);
      border-radius: 5px;
      cursor: pointer;
      padding: 8px;
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 4px;
   }

   .online-node:hover {
      background-color: var(--color-sidebar-accent);
   }

   .online-node.loading {
      opacity: 0.5;
      pointer-events: none;
   }

   .source-badge {
      font-size: 10px;
      font-weight: bold;
      border-radius: 3px;
      padding: 1px 4px;
      flex-shrink: 0;
      background-color: #555;
      color: white;
   }

   .source-badge.official {
      background-color: #2a7;
   }

   .name {
      overflow: hidden;
      white-space: nowrap;
      text-overflow: ellipsis;
      flex: 1;
   }

   .download-button {
      background: none;
      border: 1px solid var(--border);
      border-radius: 3px;
      cursor: pointer;
      padding: 2px 6px;
      font-size: 14px;
      color: var(--foreground);
      flex-shrink: 0;
   }

   .download-button:hover {
      background-color: var(--color-card);
   }
</style>
