# Particle Size and Shape

*2026 November 26*

A particle's extent was split across three roles (`Radius`, read by Sprites; `Size` and `Scale`, read by nothing), and 8d's Collision needed it settled. The size step made it one `size` and gave a particle scene a shape; its review round moved where the shape travels.

## Alternatives considered

**One `size`, the dimension's vector of full sides, vs a radius, an extent of half-sizes, or a shape worked out from the type of what writes it (decided with the user).** Full sides give ellipses and rectangles for free and draw the same visible size in either shape; Unity's `extents` are half-sizes, so "extent" would mislead. A shape deduced from types made two writers' disagreement a conflict nobody chose; a per-particle shape enum, or shapes as Fields, were more than collisions need (disks and boxes).

**`size` computed and read-only, `base_size * scale`, vs a stored `size` rules write.** A reader must see the scale already applied, and a renderer must never apply `scale` twice: rules write `base_size` (Init Size, a Table's Size column) and `scale` (Size over Life), the particle Table carries only `size`. `size` and normalized age are one notion, a derived attribute (`Derived`), with a key of its own: a read of it expands to its parts, so it is ordered after their writers - the first version keyed `size` as an ordinary role, and a reader placed before Size over Life read the previous step's `scale`. While `scale` is folded at its default, `size` is not stored at all: the Table's `size` column is `base_size`'s buffer.

**The shape a table-wide member of the particle Table, vs an inherited role the particle scene provides (the spec's first form).** As an inherited role, every driver had to answer a role only a particle scene decides, the scene's interface removed it by hand, `DataGraph` gained an order-dependent `provide_role` for one caller, and the enum lived in `slots` with a hand-written pin marker. As table data it travels with the particles, through filtered drawn Tables and into a graph scene receiving them, and the enum derives its marker in the compiler. ~~Sprites' Shape input defaults to `Particles` - the shape the Table carries - with `Disk` and `Box` overriding it: a placed built-in scene's input cannot stay unwired, so "unwired means the Table's" was not possible.~~ Sprites takes a `sprite` image instead, whose default draws the shape the Table carries (`DefaultFunction::ParticlesShape`): a function input can stay unwired, its default chosen by the scene; the shape `Box` is now `Square` (the functions plan's step 4e).

**Rules read the shape as `PARTICLE_SHAPE_IS_BOX`, declared only in the kernels of rules naming it, vs in every kernel.** In every kernel, changing the shape recompiled every kernel though only Collision (8d) reads it. ~~`PARTICLE_SHAPE_IS_BOX`~~ A rule reads the shape as a parameter of role `particle_shape`, compared with `coollab::particle_shape`'s ~~`BOX`~~ `SQUARE` (the shape renamed in the functions plan's step 4e), which the kernels calling a stage declaring it pass as a literal, a constant per system (`317-Dimension Generic.md`).

**Filters name `size`, not `base_size` or `scale`.** A renderer's filter reads the particle Table, which carries only `size`, so a condition on a part would be valid on a rule and refused on a renderer.
