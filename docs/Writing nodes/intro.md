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