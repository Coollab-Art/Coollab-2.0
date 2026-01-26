<script>
   import Node from './Node.svelte'

   let { name, nodes, tabName } = $props()
   let shortNodes = $derived(nodes.slice(0, 6))
   let collapsible = $derived(nodes.length > 6)
   let collapsed = $state(false)
   let currentNodes = $derived(collapsed ? shortNodes : nodes)
   let nameNoNumbers = $derived(name.replace(/^\d+\s/, '')) // Name should already have been stripped of numbers on the Rust side
   const toggleCollapse = () => (collapsed = !collapsed)
</script>

<div class="category">
   <div class="categoryHeader" onclick={toggleCollapse}>
      {nameNoNumbers}
   </div>
   <div class="categoryBody">
      {#each currentNodes as node}
         <Node
            imageSrc={`NodesImg/${nameNoNumbers}/${node.name}.png`}
            name={node.name}
            content={node.content}
            nodePath={`${tabName}/${name}`}
         />
      {/each}
   </div>
   {#if collapsible}
      <div class="categoryFooter" onclick={toggleCollapse}>
         {collapsed ? 'Show more...' : 'Show less'}
      </div>
   {/if}
</div>

<style>
   .category {
      border-radius: 10px;
      overflow: hidden;
      background-color: var(--color-bright);
      width: fit-content;
      height: fit-content;
   }

   .categoryHeader,
   .categoryFooter {
      background-color: var(--color-bright-brighter);
      cursor: pointer;
   }

   .categoryBody {
      display: grid;
      grid-template-columns: repeat(3, 1fr);
      grid-template-rows: auto auto;
      grid-auto-flow: row;
      overflow: hidden;
      gap: 10px;
      margin: 10px;
   }
</style>
