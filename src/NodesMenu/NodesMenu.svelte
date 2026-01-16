<script>
   import Category from './Category.svelte'
   import { invoke } from '@tauri-apps/api/core'

   let tabs = $state([
      {
         name: 'Test',
         categories: [],
      },
   ])
   let selectedTab = $state(tabs[0])

   invoke('get_nodes_lib').then((bob) => {
      tabs = bob.tabs
      selectedTab = tabs[0]
   })
</script>

<div id="menu">
   <div id="tabs">
      {#each tabs as tab}
         <div
            class="tab"
            class:selectTab={tab.name == selectedTab.name}
            onclick={() => (selectedTab = tab)}
         >
            {tab.name}
         </div>
      {/each}
   </div>
   <div id="categories">
      {#each selectedTab.categories as category}
         <Category name={category.name} nodes={category.nodes} />
      {/each}
   </div>
</div>

<style>
   #menu {
      /* Positioning */
      /* position: fixed;
    width: calc(50% - 20px);
    height: calc(50% - 20px);
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    z-index: 9999; */

      /* Children */
      display: flex;
      flex-direction: row;

      /* Style */
      overflow: hidden;
      background-color: rgba(0, 0, 0, 0.95); /* Slightly transparent black */
      border-radius: 8px; /* Optional rounded corners */
      box-shadow: 0 0 10px rgba(0, 0, 0, 0.5);
   }

   #tabs {
      background-color: var(--color-background);
      width: fit-content;
      padding: 5px;
      display: flex;
      flex-direction: column;
      overflow: auto;
      border-right: 2px solid var(--color-text);
   }

   .tab {
      text-align: left;
      cursor: pointer;
   }

   .tab:hover {
      background-color: var(--color-medium);
   }

   .selectTab,
   .selectTab:hover {
      background-color: var(--color-bright);
   }

   #categories {
      background-color: var(--color-medium);
      width: 100%;
      height: 100%;
      overflow: auto;
      display: flex;
      flex-wrap: wrap;
      gap: 10px;
      padding: 10px;
      align-items: top;
      justify-items: top;
   }
</style>
