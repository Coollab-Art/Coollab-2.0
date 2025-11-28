<script>
  // List of gradient stops
  // Each stop has: { color: '#rrggbb', pos: 0–100 }
  export let stops = [
    { color: "#ff0000", pos: 0 },
    { color: "#0000ff", pos: 100 },
  ]

  export let angle = 90 // degrees

  // Notify parent when updated
  export let onChange = () => {}

  function update() {
    onChange({
      angle,
      stops,
      gradient: `linear-gradient(${angle}deg, ${stops
        .map((s) => `${s.color} ${s.pos}%`)
        .join(", ")})`,
    })
  }

  function addStop() {
    stops = [...stops, { color: "#ffffff", pos: 50 }]
    update()
  }

  function removeStop(i) {
    stops = stops.filter((_, idx) => idx !== i)
    update()
  }
</script>

<div style="display:flex; flex-direction:column; gap:0.5rem; width:300px">
  <label>
    Angle:
    <input
      type="number"
      bind:value={angle}
      min="0"
      max="360"
      on:input={update}
    />
  </label>

  {#each stops as stop, i}
    <div style="display:flex; gap:0.5rem; align-items:center">
      <input type="color" bind:value={stop.color} on:input={update} />
      <input
        type="range"
        min="0"
        max="100"
        bind:value={stop.pos}
        on:input={update}
      />
      <span>{stop.pos}%</span>
      <button on:click={() => removeStop(i)}>×</button>
    </div>
  {/each}

  <button on:click={addStop}>Add Stop</button>
</div>
