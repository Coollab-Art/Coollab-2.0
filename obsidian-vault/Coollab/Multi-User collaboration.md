- G-doc-like, where several people can edit the project at the same time
- Or maybe just during performance, being able to control it from several sources

## Groundwork laid by the [[Command]] system

Nothing multi-user is built; these are the conclusions from `177-Command and Edit.md` that shape it, and the three v1 decisions that keep the door open.

- The `Edit` is the replication unit, not the `Command`. A command is intent against *local* state (it may read the hot-reloaded nodes library, mint ids, open UI), so replaying it elsewhere is not guaranteed to converge; edits are fully determined, id-carrying, small and document-only. Add a site id and a Lamport clock to `Edit` when the time comes.
- Peer-to-peer and offline editing are both wanted, so the target is a CRDT, not a relay server assigning a total order (simpler, but can do neither).
- A node graph is the easy end of the CRDT problem: an add-wins OR-set of nodes keyed by globally unique id, LWW registers for position and payload fields, and - since an input holds at most one wire - an input pin as a LWW register rather than a set, which is also what a user expects when two people wire into the same input. A text CRDT (`yrs`, `automerge`) only for editable text fields.
- Per-user undo is *selective undo*: each peer's history holds its own edits and undoing one is a new forward operation. Undoing your own AddNode must kill wires a collaborator since attached; undo of a MoveNode stomps a concurrent move; the redo stack drops when a remote edit touches the same target. Undo across a merge is the hard part - know this before promising the feature.
- What v1 locked in so that this retrofits: globally unique `NodeId { site, counter }` minted by Coollab (a per-session counter cannot work peer-to-peer); atomic, policy-free `Edit`s (`RemoveWire` then `AddWire` commutes, a displacing connect does not); wires as values rather than entities (what makes an OR-set of wires work). Per-frame `NodesMoved` from [[egui-noodle]] is what would let a collaborator see a drag rather than a teleport.
- What is left of the [[Loro]] design (`207-Project Document and Sync.md`, the shared folder is built): incoming changes held in [[Perform Mode]], LAN live editing with the live channel (phase 7, deferred until the need shows), history trimming and the format-upgrade epoch (see [[Serialization]]).

## Friction: copies two peers make concurrently

- Two peers converging the same graph scene at once each copy the stand-in of its image Inputs (step 11b7, `default_function_copy_edits`): each mints its own Checkerboard copy and writes the scene's whole `Dependencies` map with `Edit::SetDependencies`, so the map is last-writer-wins as a whole. The loser's copy survives, unused by the map, and so may the UiNode its Input owns for it (`owned_id` is derived from the scene it places, which differs per peer): an Input shown on its own may then read a different copy of the Checkerboard than the UiNodes placing its scene. Not verified with two peers yet.
	- The same shape for any two peers copying one library entry concurrently (placing the same Brick): two copies of one origin and version, each referenced by half of the document.
	- Dedupe copies by origin and version after a merge: one copy kept per (origin, version), every reference to the others rewritten to it, the others removed? Needs a deterministic pick (the smallest `SceneId`), so both peers converge to the same one without talking.
	- Or derive a library copy's `SceneId` from its origin and version (as `owned_id` derives an owned UiNode's), so two peers mint the same copy and the CRDT merges them? Breaks "Update only this one", which splits a copy from others of the same version.
	- Or write `Dependencies` per key (a Loro map per entry) rather than whole, so two peers' maps merge instead of one winning? Still leaves two copies.
