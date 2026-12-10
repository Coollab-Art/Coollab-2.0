// Cloudflare Pages Function: receives a bug report or feedback from the
// Coollab editor (`src/apps/editor/src/feedback/send.rs`), stores it in R2
// and tells the team on Discord.
//
// Bindings, set in the Cloudflare dashboard (Pages project > Settings):
//   FEEDBACK                  R2 bucket the reports are stored in
//   DISCORD_FEEDBACK_WEBHOOK  secret: the private channel's webhook URL
// What we receive and for how long: the privacy page (content/Privacy.md).
// Discord only ever gets the id, the kind, the first line of the error the
// report is about and the start of the message - never the email, the log,
// the project or the performance report.

/** The editor sends at most 25 MB: a log, a performance report with its trace, and the project. The editor's `MAX_BODY_BYTES` (`src/apps/editor/src/feedback/send.rs`) is the same: `scripts/check_feedback_limits.py` checks it. */
const MAX_BODY_BYTES = 25 * 1024 * 1024
// The editor refuses a longer message or email before sending (`src/apps/editor/src/feedback/mod.rs`), with the same numbers: checked by the same script.
const MAX_MESSAGE_CHARS = 20_000
const MAX_ABOUT_CHARS = 100_000
const MAX_EMAIL_CHARS = 320
const MAX_VERSION_CHARS = 100
/** How much of the message, and of the error's headline, the Discord notification shows. */
const EXCERPT_CHARS = 300
const KINDS = ["bug", "feedback"]
/** Reports accepted per day, all senders together: what a flood can cost. */
const REPORTS_PER_DAY = 300
/** The most a log may weigh once uncompressed, as its gzip trailer says. */
const MAX_UNPACKED_LOG_BYTES = 64 * 1024 * 1024
/** The same for a performance report, which compresses tenfold and more. */
const MAX_UNPACKED_PERFORMANCE_BYTES = 512 * 1024 * 1024
/** A bug report's parts: each sent base64'd in its field, and stored as its own file, apart from `report.json`. */
const PARTS = [
  {
    field: "log_gzip_base64",
    file: "log.txt.gz",
    contentType: "application/gzip",
    name: "a log",
    validateBytes: (bytes, name) => validateGzip(bytes, name, MAX_UNPACKED_LOG_BYTES),
  },
  {
    field: "project_zip_base64",
    file: "project.zip",
    contentType: "application/zip",
    name: "a project",
    validateBytes: validateZip,
  },
  {
    field: "performance_gzip_base64",
    file: "performance.json.gz",
    contentType: "application/gzip",
    name: "a performance report",
    validateBytes: (bytes, name) => validateGzip(bytes, name, MAX_UNPACKED_PERFORMANCE_BYTES),
  },
]
const PART_FIELDS = PARTS.map((part) => part.field)
/** Every field a report may have. */
const FIELDS = ["kind", "message", "email", "version", "about", "project_omitted_bytes", ...PART_FIELDS]

export async function onRequestPost(context) {
  return handle(context.request, context.env)
}

/** The whole endpoint, without the Pages wrapper, for the tests. */
export async function handle(request, env) {
  const declared = Number(request.headers.get("Content-Length") ?? 0)
  if (declared > MAX_BODY_BYTES) return problem(413, "the report is over 25 MB")
  const text = await request.text()
  if (text.length > MAX_BODY_BYTES) return problem(413, "the report is over 25 MB")

  let body
  try {
    body = JSON.parse(text)
  } catch {
    return problem(400, "the report is not JSON")
  }
  const invalid = validate(body)
  if (invalid) return problem(400, invalid)

  const now = new Date()
  if (await reportsOn(env.FEEDBACK, now) >= REPORTS_PER_DAY) {
    return problem(429, "too many reports today - try again tomorrow")
  }
  const id = reportId(now)
  const report = Object.fromEntries(Object.entries(body).filter(([field]) => !PART_FIELDS.includes(field)))
  await Promise.all([
    env.FEEDBACK.put(`${id}/report.json`, JSON.stringify(report, null, 2), {
      httpMetadata: { contentType: "application/json" },
    }),
    ...PARTS.filter((part) => body[part.field]).map((part) =>
      env.FEEDBACK.put(`${id}/${part.file}`, decodeBase64(body[part.field]), {
        httpMetadata: { contentType: part.contentType },
      }),
    ),
  ])
  if (env.DISCORD_FEEDBACK_WEBHOOK) {
    // A notification that fails loses nothing: the report is stored.
    await fetch(env.DISCORD_FEEDBACK_WEBHOOK, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        content: discordMessage(id, report),
        // Whatever the message says, it pings nobody.
        allowed_mentions: { parse: [] },
      }),
    }).catch(() => {})
  }
  return new Response(JSON.stringify({ id }), {
    headers: { "Content-Type": "application/json" },
  })
}

/** Why the report is refused, or `null` when it is fine. */
export function validate(body) {
  if (typeof body !== "object" || body === null || Array.isArray(body)) return "the report is not an object"
  if (!KINDS.includes(body.kind)) return `"kind" must be one of ${KINDS.join(", ")}`
  if (typeof body.message !== "string") return `"message" must be a string`
  if (body.message.length > MAX_MESSAGE_CHARS) return `"message" is over ${MAX_MESSAGE_CHARS} characters`
  if (body.message.trim() === "" && !body.about) return "the report says nothing"
  if (typeof body.version !== "string" || body.version.length > MAX_VERSION_CHARS) return `"version" is missing`
  if (body.email != null) {
    if (typeof body.email !== "string" || body.email.length > MAX_EMAIL_CHARS || !/^[^\s@]+@[^\s@]+$/.test(body.email)) {
      return `"email" is not an email address`
    }
  }
  if (body.about != null && (typeof body.about !== "string" || body.about.length > MAX_ABOUT_CHARS)) {
    return `"about" must be a string of at most ${MAX_ABOUT_CHARS} characters`
  }
  for (const part of PARTS) {
    const invalid = validatePart(body, part)
    if (invalid) return invalid
  }
  // A project too big for the body, left out: only its size is said.
  if (body.project_omitted_bytes != null) {
    if (body.kind !== "bug") return "only a bug report carries a project"
    if (body.project_zip_base64 != null) return "a report carries its project or says it left it out, not both"
    if (!Number.isSafeInteger(body.project_omitted_bytes) || body.project_omitted_bytes < 0) {
      return `"project_omitted_bytes" must be a size in bytes`
    }
  }
  // Anything else would be stored unchecked, and unannounced on the privacy page.
  const unknown = Object.keys(body).find((field) => !FIELDS.includes(field))
  return unknown ? `"${unknown}" is not a field of a report` : null
}

/** Why `part` of a bug report is refused, or `null` (absent is fine). */
function validatePart(body, part) {
  const value = body[part.field]
  if (value == null) return null
  if (body.kind !== "bug") return `only a bug report carries ${part.name}`
  if (typeof value !== "string" || !/^[A-Za-z0-9+/]*={0,2}$/.test(value)) {
    return `"${part.field}" is not base64`
  }
  return part.validateBytes(decodeBase64(value), part.name)
}

/**
 * Why the project, a zipped project folder, is refused, or `null`. Only its
 * first bytes are checked: what a zip says it unpacks to is spread over its
 * entries, so it is unpacked with a cap (`scripts/fetch_report.py`).
 */
function validateZip(bytes) {
  const isZip = bytes.length >= 4 && bytes[0] === 0x50 && bytes[1] === 0x4b && bytes[2] === 0x03 && bytes[3] === 0x04
  return isZip ? null : "the project is not a zip"
}

/**
 * Why a gzipped `part` is refused, or `null`: it must be gzip, and say it
 * unpacks to at most `maxUnpackedBytes`. The size is the gzip trailer's
 * claim, which a crafted file can fake - checking it for real means
 * unpacking, more CPU than a request gets - so a part is still unpacked with
 * a cap when read.
 */
export function validateGzip(bytes, part = "the log", maxUnpackedBytes = MAX_UNPACKED_LOG_BYTES) {
  if (bytes.length < 18 || bytes[0] !== 0x1f || bytes[1] !== 0x8b) return `${part} is not gzip`
  const end = bytes.length
  const unpacked = (bytes[end - 4] | (bytes[end - 3] << 8) | (bytes[end - 2] << 16) | (bytes[end - 1] << 24)) >>> 0
  if (unpacked > maxUnpackedBytes) return `${part} unpacks to over ${maxUnpackedBytes / 1024 / 1024} MB`
  return null
}

/** How many reports `now`'s day already holds, counted from the bucket itself: no counter to keep, no IP address stored. */
export async function reportsOn(bucket, now) {
  const listed = await bucket.list({ prefix: `${now.toISOString().slice(0, 10)}-`, limit: 1000 })
  // A full page is more reports than any day's cap allows.
  if (listed.truncated) return Infinity
  return listed.objects.filter((object) => object.key.endsWith("/report.json")).length
}

/** `2026-10-18-3f2a9c1e`: sorts by day, and is what a user quotes to have it deleted. */
export function reportId(now) {
  return `${now.toISOString().slice(0, 10)}-${crypto.randomUUID().slice(0, 8)}`
}

function discordMessage(id, report) {
  const kind = report.kind === "bug" ? "Bug report" : "Feedback"
  // An error's details start with its one-line headline; the rest (fixes, children, backtrace) stays in the stored report.
  const headline = report.about?.split("\n", 1)[0].trim()
  const error = headline ? `> ${excerpt(headline)}\n` : ""
  return `**${kind}** \`${id}\` (${report.version})\n${error}${excerpt(report.message) || "_no message_"}`
}

/** The start of `text`, as much as the Discord notification shows. */
function excerpt(text) {
  return text.length > EXCERPT_CHARS ? `${text.slice(0, EXCERPT_CHARS)}...` : text
}

/** A plain loop: a callback per byte costs a Worker's CPU time on a 25 MB report. */
function decodeBase64(base64) {
  const text = atob(base64)
  const bytes = new Uint8Array(text.length)
  for (let index = 0; index < text.length; index++) bytes[index] = text.charCodeAt(index)
  return bytes
}

function problem(status, message) {
  return new Response(JSON.stringify({ error: message }), {
    status,
    headers: { "Content-Type": "application/json" },
  })
}
