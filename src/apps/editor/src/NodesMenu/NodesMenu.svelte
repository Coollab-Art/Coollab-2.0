<script>
   import Category from './Category.svelte'
   import OnlineNode from './OnlineNode.svelte'
   import { getNodesLibraryState } from './NodesLibraryState.svelte'
   import { invoke } from '@tauri-apps/api/core'
   import { listen } from '@tauri-apps/api/event'
   import { onDestroy } from 'svelte'

   const libState = getNodesLibraryState()
   let selectedTabIndex = $state(0)

   // Online tab state
   let onlineShaders = $state([])
   let onlineLoading = $state(false)
   let onlineFetched = $state(false)
   let searchQuery = $state('')
   let onlineHasMore = $state(false)

   let tabCount = $derived(libState.library ? libState.library.tabs.length : 0)
   let isOnlineTab = $derived(selectedTabIndex === tabCount)
   let filteredShaders = $derived(
      onlineShaders.filter((s) =>
         s.name.toLowerCase().includes(searchQuery.toLowerCase()),
      ),
   )

   // Listen for streaming batches
   const unlistenBatch = listen('online_shaders_batch', (event) => {
      onlineShaders = [...onlineShaders, ...event.payload.shaders]
   })
   const unlistenDone = listen('online_shaders_done', (event) => {
      onlineLoading = false
      onlineHasMore = event.payload.has_more
   })

   onDestroy(async () => {
      ;(await unlistenBatch)()
      ;(await unlistenDone)()
   })

   function loadOnlineShaders() {
      if (onlineFetched || onlineLoading) return
      onlineFetched = true
      onlineLoading = true
      invoke('fetch_online_shaders')
   }

   function loadMoreShaders() {
      if (onlineLoading || !onlineHasMore) return
      onlineLoading = true
      invoke('fetch_more_online_shaders')
   }

   function onCategoriesScroll(event) {
      if (!isOnlineTab) return
      const element = event.target
      const nearBottom =
         element.scrollHeight - element.scrollTop - element.clientHeight < 200
      if (nearBottom) {
         loadMoreShaders()
      }
   }

   function selectTab(index) {
      selectedTabIndex = index
      if (index === tabCount) {
         loadOnlineShaders()
      }
   }
</script>

<div id="menu">
   {#if libState.library !== null}
      <div id="tabs" class="bg-sidebar text-sidebar-foreground">
         {#each libState.library.tabs as tab, index (index)}
            <div
               class="tab"
               class:selectTab={selectedTabIndex === index}
               onclick={() => selectTab(index)}
            >
               {tab.name}
            </div>
         {/each}
         <div
            class="tab"
            class:selectTab={isOnlineTab}
            onclick={() => selectTab(tabCount)}
         >
            Online
         </div>
      </div>
      <div id="categories" onscroll={onCategoriesScroll}>
         {#if isOnlineTab}
            <div id="online-content">
               <input
                  type="text"
                  placeholder="Search shaders..."
                  bind:value={searchQuery}
                  class="search-input"
               />
               <div class="online-grid">
                  {#each filteredShaders as shader, i (shader.source + ':' + shader.name + ':' + i)}
                     <OnlineNode name={shader.name} source={shader.source} />
                  {/each}
               </div>
               {#if onlineLoading}
                  <div class="status-message">Loading more shaders...</div>
               {:else if onlineShaders.length === 0}
                  <div class="status-message">No shaders found.</div>
               {:else if filteredShaders.length === 0}
                  <div class="status-message">No shaders match your search.</div>
               {/if}
               {#if !onlineLoading && onlineHasMore}
                  <button class="load-more-button" onclick={loadMoreShaders}>
                     Load more shaders
                  </button>
               {/if}
            </div>
         {:else}
            {#each libState.library.tabs[selectedTabIndex].categories as category}
               <Category
                  name={category.name}
                  nodes={category.nodes}
                  tabName={libState.library.tabs[selectedTabIndex].name}
               />
            {/each}
         {/if}
      </div>
   {/if}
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
      border-radius: 8px; /* Optional rounded corners */
      box-shadow: 0 0 10px rgba(0, 0, 0, 0.5);
   }

   #tabs {
      width: fit-content;
      padding: 5px;
      display: flex;
      flex-direction: column;
      overflow: auto;
      border-right: 2px solid var(--border);
   }

   .tab {
      text-align: left;
      cursor: pointer;
   }

   .tab:hover {
      background-color: var(--card);
   }

   .selectTab,
   .selectTab:hover {
      background-color: var(--color-sidebar-accent);
   }

   #categories {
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

   #online-content {
      width: 100%;
      display: flex;
      flex-direction: column;
      gap: 8px;
   }

   .search-input {
      width: 100%;
      padding: 8px;
      border: 1px solid var(--border);
      border-radius: 5px;
      background-color: var(--color-card);
      color: var(--foreground);
      font-size: 14px;
   }

   .search-input:focus {
      outline: none;
      border-color: var(--color-sidebar-accent);
   }

   .online-grid {
      display: grid;
      grid-template-columns: repeat(auto-fill, minmax(200px, 1fr));
      gap: 6px;
   }

   .status-message {
      padding: 20px;
      text-align: center;
      color: var(--foreground);
      opacity: 0.7;
   }

   .status-message.error {
      color: red;
      opacity: 1;
   }

   .load-more-button {
      width: 100%;
      padding: 10px;
      border: 1px solid var(--border);
      border-radius: 5px;
      background-color: var(--color-card);
      color: var(--foreground);
      cursor: pointer;
      font-size: 14px;
   }

   .load-more-button:hover {
      background-color: var(--color-sidebar-accent);
   }
</style>
