// Cloudflare Pages Function: serves the tutorials-playlist video list.

const PLAYLIST_ID = "PLuMMMaL5kN3mG6fSeSYTqC-sc_OTX3unQ"
const CACHE_SECONDS = 300

export async function onRequestGet(context) {
  // Edge cache: Pages Functions responses are NOT cached by Cache-Control
  // alone, the Cache API must be used explicitly. This keeps YouTube quota
  // usage negligible no matter the traffic (or abuse) on this endpoint.
  const cache = caches.default
  const cached = await cache.match(context.request)
  if (cached) return cached

  const videos = []
  let pageToken = ""
  do {
    const response = await fetch(
      `https://www.googleapis.com/youtube/v3/playlistItems?part=snippet&maxResults=50&playlistId=${PLAYLIST_ID}&key=${context.env.YOUTUBE_API_KEY}&pageToken=${pageToken}`,
    )
    if (!response.ok) return new Response("YouTube API error", { status: 502 })
    const data = await response.json()
    for (const item of data.items) {
      const videoId = item.snippet?.resourceId?.videoId
      if (videoId) videos.push({ id: videoId, title: item.snippet.title })
    }
    pageToken = data.nextPageToken ?? ""
  } while (pageToken)

  const response = new Response(JSON.stringify(videos), {
    headers: {
      "Content-Type": "application/json",
      // New videos appear within CACHE_SECONDS (edge + browser cache).
      "Cache-Control": `public, max-age=${CACHE_SECONDS}, s-maxage=${CACHE_SECONDS}`,
      // The list is public data - allow dev servers (localhost / LAN) to fetch it.
      "Access-Control-Allow-Origin": "*",
    },
  })
  context.waitUntil(cache.put(context.request, response.clone()))
  return response
}
