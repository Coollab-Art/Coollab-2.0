<script>
  import { invoke } from "@tauri-apps/api/core"
  let { name, imageSrc, content } = $props()
</script>

<div
  class="node"
  onclick={() => invoke("select_node", { nodeContent: content })}
>
  <img src={imageSrc} />
  <div class="text">{name}</div>
</div>

<style>
  .node {
    background-color: var(--color-medium);
    /* border: 1px solid var(--color-accent); */
    border-radius: 5px;
    cursor: pointer;
    /* width: fit-content; */
    padding: 5px;
    width: 75px;
  }

  .node img {
    width: 75px;
    height: 75px;
    object-fit: cover;
    display: block;
  }

  .node .text {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: clip; /* or ellipsis */
    width: 75px; /* match the image width */
    /* box-sizing: border-box; */
  }
</style>
