<script>
  import { listen, emit } from "@tauri-apps/api/event"
  let playing = $state(true)
  const togglePlaying = async () => {
    playing = !playing
    emit("set_playing", playing)
  }
  listen("set_playing", (event) => {
    playing = event.payload
  })
</script>

<button onclick={togglePlaying}>
  {playing ? "Pause" : "Play"}
</button>
