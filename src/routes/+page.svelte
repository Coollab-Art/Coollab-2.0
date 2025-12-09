<script lang="ts">
  import { invoke } from "@tauri-apps/api/core"
  import PlayButton from "../PlayButton.svelte"
  import ColorGradient from "../ColorGradient.svelte"
  import NodesMenu from "../NodesMenu/NodesMenu.svelte"

  let name = $state("")
  let greetMsg = $state("")

  async function greet(event: Event) {
    event.preventDefault()
    greetMsg = await invoke("greet", { name })
  }
  let currentGradient = $state({})

  function hexToRgba(hex) {
    // Remove the leading '#' if present
    hex = hex.replace(/^#/, "")

    let r,
      g,
      b,
      a = 1

    if (hex.length === 3) {
      // Short form "#f00"
      r = parseInt(hex[0] + hex[0], 16)
      g = parseInt(hex[1] + hex[1], 16)
      b = parseInt(hex[2] + hex[2], 16)
    } else if (hex.length === 6) {
      // Full form "#ff0000"
      r = parseInt(hex.slice(0, 2), 16)
      g = parseInt(hex.slice(2, 4), 16)
      b = parseInt(hex.slice(4, 6), 16)
    } else if (hex.length === 8) {
      // Full form with alpha "#ff0000ff"
      r = parseInt(hex.slice(0, 2), 16)
      g = parseInt(hex.slice(2, 4), 16)
      b = parseInt(hex.slice(4, 6), 16)
      a = parseInt(hex.slice(6, 8), 16) / 255
    } else {
      throw new Error("Invalid hex color")
    }

    // Normalize to 0–1 range
    return {
      r: r / 255,
      g: g / 255,
      b: b / 255,
      a: a,
    }
  }

  function handleGradientChange(g) {
    currentGradient = g // { angle, stops, gradient }
    invoke("set_variable", {
      name: "test_color_gradient",
      value: {
        stops: g.stops.map((e) => {
          return {
            position: e.pos / 100,
            color: hexToRgba(e.color),
          }
        }),
      },
    })
  }
</script>

<main class="container">
  <h1>Welcome to Tauri + Svelte</h1>

  <div id="bob">Hello</div>

  <PlayButton />

  <ColorGradient onChange={handleGradientChange} />

  <div
    style="width:200px;height:40px;margin-top:1rem;background:{currentGradient?.gradient}"
  ></div>

  <NodesMenu />
</main>

<style>
  :root {
    --color-bright: #323943;
    --color-bright-brighter: #444b56;
    --color-medium: #1c2025;
    --color-medium-darker: #0e1217;
    --color-background: #101214;
    --color-text: #e4e9e8;
    --color-accent: #4d72e3;
    --color-accent-brighter: #6e97ff;
  }
  #bob {
    width: 100px;
    height: 100px;
  }

  * {
    font-family: Inter, Avenir, Helvetica, Arial, sans-serif;
    font-size: 16px;
    line-height: 24px;
    font-weight: 400;
    color: var(--color-text);

    /* background-color: transparent; To be able to see wgpu below */

    font-synthesis: none;
    text-rendering: optimizeLegibility;
    -webkit-font-smoothing: antialiased;
    -moz-osx-font-smoothing: grayscale;
    -webkit-text-size-adjust: 100%;
  }

  .container {
    margin: 0;
    padding-top: 10vh;
    display: flex;
    flex-direction: column;
    justify-content: center;
    text-align: center;
  }

  h1 {
    text-align: center;
  }

  @media (prefers-color-scheme: dark) {
    :root {
      color: #f6f6f6;
    }
  }
</style>
