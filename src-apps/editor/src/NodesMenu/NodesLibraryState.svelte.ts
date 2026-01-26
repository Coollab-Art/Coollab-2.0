import { getContext, setContext } from 'svelte'

export class NodesLibraryState {
   library = $state(null)
}

const KEY = Symbol('NodesLibraryState')

export function initNodesLibraryState() {
   return setContext(KEY, new NodesLibraryState())
}

export function getNodesLibraryState() {
   return getContext<NodesLibraryState>(KEY)
}
