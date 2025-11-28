<script lang="ts">
  import { invoke } from "@tauri-apps/api/core"
  import PlayButton from "../PlayButton.svelte"
  import ColorGradient from "../ColorGradient.svelte"

  let name = $state("")
  let greetMsg = $state("")

  async function greet(event: Event) {
    event.preventDefault()
    greetMsg = await invoke("greet", { name })
  }
  let currentGradient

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
        // stops: [
        //   { position: 0, color: { r: 1, g: 0, b: 0, a: 1 } },
        //   { position: 1, color: { r: 0, g: 1, b: 0, a: 1 } },
        // ],
      },
    })
  }
</script>

<main class="container">
  <h1>Welcome to Tauri + Svelte</h1>

  <div id="bob">Hello</div>

  <PlayButton />

  <ColorGradient onChange={handleGradientChange} />

  <!-- Optional preview of the CSS gradient -->
  <div
    style="width:200px;height:40px;margin-top:1rem;background:{currentGradient?.gradient}"
  ></div>
</main>

<style>
  #bob {
    width: 100px;
    height: 100px;
  }

  * {
    font-family: Inter, Avenir, Helvetica, Arial, sans-serif;
    font-size: 16px;
    line-height: 24px;
    font-weight: 400;

    color: #0f0f0f;
    background-color: blue;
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

  .logo {
    height: 6em;
    padding: 1.5em;
    will-change: filter;
    transition: 0.75s;
  }

  .row {
    display: flex;
    justify-content: center;
  }

  a {
    font-weight: 500;
    color: #646cff;
    text-decoration: inherit;
  }

  a:hover {
    color: #535bf2;
  }

  h1 {
    text-align: center;
  }

  input,
  button {
    border-radius: 8px;
    border: 1px solid transparent;
    padding: 0.6em 1.2em;
    font-size: 1em;
    font-weight: 500;
    font-family: inherit;
    color: #0f0f0f;
    background-color: #ffffff;
    transition: border-color 0.25s;
    box-shadow: 0 2px 2px rgba(0, 0, 0, 0.2);
  }

  button {
    cursor: pointer;
  }

  button:hover {
    border-color: #396cd8;
  }
  button:active {
    border-color: #396cd8;
    background-color: #e8e8e8;
  }

  input,
  button {
    outline: none;
  }

  #greet-input {
    margin-right: 5px;
  }

  @media (prefers-color-scheme: dark) {
    :root {
      color: #f6f6f6;
    }

    a:hover {
      color: #24c8db;
    }

    input,
    button {
      color: #ffffff;
      background-color: #0f0f0f98;
    }
    button:active {
      background-color: #0f0f0f69;
    }
  }
</style>
