## Getting started

`npm install`

`npm run tauri dev`
`npx tauri dev --no-watch`

`cargo watch -q -c -x "test -p parsing -- --no-capture"`

## Adding a new Variable type

- In `src-variables/src` create a new var_xxx file
- In `src/Variables/Widgets` add a new Svelte component
- Use that component in `src/Variables/AnyVariable`

##

Only create a new package for:
- compiler
- runtime
- UI (main tauri app)
- anything that needs to be shared between several of the packages above

## Error Messages

- Don't just say what is wrong, propose solutions ("Try to reboot your computer", etc.)

#### Build great debug tools

They will help you a lot later down the road. And they can also be helpful to users, so keep them in the final build: for example to view the history, or the registries.