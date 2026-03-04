<script>
   import { invoke } from '@tauri-apps/api/core'
   let { name, imageSrc, content, nodePath } = $props()
</script>

<div
   class="node"
   onclick={() =>
      invoke('select_node', { nodeContent: content, nodePath: nodePath, nodeName: name })}
>
   <img src={imageSrc} />
   <div class="text">{name}</div>
</div>

<style>
   .node {
      background-color: red;
      /* border: 1px solid var(--color-accent); */
      border-radius: 5px;
      cursor: pointer;
      /* width: fit-content; */
      padding: 5px;
      width: 150px;
   }

   .node img {
      width: 150px;
      height: 150px;
      object-fit: cover;
      display: block;
   }

   .node .text {
      overflow: hidden;
      white-space: nowrap;
      text-overflow: clip; /* or ellipsis */
      width: 150px; /* match the image width */
      /* box-sizing: border-box; */
   }
</style>
