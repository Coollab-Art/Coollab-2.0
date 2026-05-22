## Notes

Maybe metadata is defined in JSON just like ISF, and data in Presets? (Having data in JSON it easier to match with ISF) Maybe both the data and metadata in JSON define the Default preset, and then users can create presets (which save both data and metadata (and maybe don't save metadata if they have not changed anything compared to default preset, and if metadata is missing then use the ones from default preset)) If users save a Default preset, it will take precedence over the one defined in json.

## TODO

- [ ] How to parse wgsl containing some `"My variable"` syntax? Maybe replace it first, then run naga ?
- [ ] Maybe force glsl as the gpu language ? To avoid duplication and confusion ?
- [ ] Use JSON or YAML for the Coollab section where you set all your params etc? (we could even provide a schema so that vscode can autocomplete). Users could declare their inputs, the name of the node (if they want to use characters that are not valid as a file name), keywords / alternative names for search, etc. How to handle optional input syntax ? (e.g. input that only appears based on the value of another input) And enums ? And type syntax (eg "UV->sRGB") ? Doesn't it make the syntax uglier to declare INPUTs ? (but autocomplete! and easier parsing for me !! And more compatible with ISF?? maybe we should align our syntax with them?) Makes it easy to parse documentation for each input! And global documentation for the node! Also using yaml means i don't have to choose between glsl or wgsl syntax to declare input variables! And we can use Serde to deserialize the JSON into the struct: the same struct can be filled manually in code when declaring nodes in rust, this makes it very easy we reuse the same syntax.
- [ ] How do the vscode autocomplete know about the variables declared as INPUTs ? It will think its undefined variables. Maybe the "My Var" syntax prevents it from analyzing it too much, without causing ugly errors (but still we will not get autocomplete and type checking for those vars!)
- [ ] Specify the color space of some inputs (reference another input of type "Color Space" that defines which color space to use)
- [ ] For optional inputs, use a bit of Lua so users can write custom conditions?

Most nodes can have their default preset in json inside the file, so you only need to share one file!! That's very handy. Only nodes with multi presets need a separate preset file