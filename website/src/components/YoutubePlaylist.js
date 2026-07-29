import React, { useState, useEffect } from "react"
import styles from "./YoutubePlaylist.module.css"

// The YouTube API key stays server-side: this Cloudflare Pages Function
// (website/functions/api/playlist.js) queries YouTube for us. Absolute URL so
// dev servers (localhost / LAN) also get the live list.
const PLAYLIST_ENDPOINT = "https://coollab-art.com/api/playlist"

async function fetchPlaylistVideos() {
  const response = await fetch(PLAYLIST_ENDPOINT)
  if (!response.ok) throw new Error(`playlist endpoint: ${response.status}`)
  const videos = await response.json()
  return videos.map(({ id, title }) => ({
    id,
    // Strip the boilerplate prefix ("Coollab Tutorial #1 | ...") - the list
    // numbers the videos itself.
    title: title.replace(/^Coollab Tutorial[^|]*\|\s*/i, ""),
  }))
}

// Playlist player with an always-visible list of the videos next to it (the
// bare YouTube iframe only shows the playlist as a hidden overlay tray).
// The list is fetched from the YouTube API on page load, so it always matches
// the playlist. If the fetch fails we fall back to the official embed alone.
export default function ({ id }) {
  const [videos, setVideos] = useState(null)
  const [failed, setFailed] = useState(false)
  // null until the user picks a video from the list: the iframe then uses the
  // official `videoseries` embed, which plays the playlist from the start
  // without waiting for our fetch (and never reloads when the list arrives).
  const [currentIndex, setCurrentIndex] = useState(null)

  useEffect(() => {
    fetchPlaylistVideos()
      .then(setVideos)
      .catch(() => setFailed(true))
  }, [])

  const src =
    currentIndex === null
      ? `https://www.youtube.com/embed/videoseries?list=${id}`
      : `https://www.youtube.com/embed/${videos[currentIndex].id}?list=${id}&autoplay=1`

  return (
    <div className={failed ? undefined : styles.container}>
      <div className={styles.player}>
        <iframe
          src={src}
          title="Tutorials playlist"
          frameBorder="0"
          allow="accelerometer; autoplay; clipboard-write; encrypted-media; gyroscope; picture-in-picture"
          allowFullScreen
        ></iframe>
      </div>
      {!failed && (
        <ol className={styles.list}>
          {(videos ?? []).map((video, index) => (
            <li key={video.id}>
              <button
                className={`${styles.item} ${
                  index === (currentIndex ?? 0) ? styles.active : ""
                }`}
                onClick={() => setCurrentIndex(index)}
              >
                <img
                  className={styles.thumbnail}
                  src={`https://i.ytimg.com/vi/${video.id}/mqdefault.jpg`}
                  alt=""
                  loading="lazy"
                />
                <span>
                  {index + 1}. {video.title}
                </span>
              </button>
            </li>
          ))}
        </ol>
      )}
    </div>
  )
}
