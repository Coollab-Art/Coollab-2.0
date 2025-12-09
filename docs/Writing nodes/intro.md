You can have several languages in one file (e.g. a wgsl implementation that will run on the GPU, and a Lua implementation for the CPU). This code blocks are separated with the markdown code block syntax:

```wgsl
fn main()
{
    // ...
}
```

```lua
function Main()
end
```

Using an extension like [hediet.hediet-power-tools](https://marketplace.visualstudio.com/items?itemName=hediet.hediet-power-tools) allows you to get autocomplete and everything inside markdown code blocks (provided you have the standard extensions / LSP for each language).

For the gpu implementation of nodes, you can choose either `wgsl` or `glsl` as your shader language. If you don't know what to use:
- `glsl` is the most common one, almost all tutorials you will find will use glsl
- `wgsl` is the more modern one. This is what Coollab uses internally and for all the core nodes, and it has bit of a nicer, more modern syntax. It shouldn't be too hard to translate any glsl code from a tutorial to wgsl.

**So we would suggest using wgsl**, but if you prefer using glsl that's completely fine!