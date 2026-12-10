// The feedback endpoint (functions/api/feedback.js), against a fake R2 and
// Discord. Run with `npm run test:functions`.

import assert from "node:assert/strict"
import { test } from "node:test"
import { gzipSync } from "node:zlib"
import { handle, reportId, validate, validateGzip } from "../functions/api/feedback.js"

const report = {
  kind: "bug",
  message: "the preview stays black",
  email: null,
  version: "2.0.0-alpha.1 (32d4f17c)",
  about: null,
  log_gzip_base64: gzipSync("2026-10-18 12:00:00.000 INFO  [system] Coollab").toString("base64"),
  // A zip's local file header, which is all the endpoint checks.
  project_zip_base64: Buffer.from("PK\x03\x04 the project folder").toString("base64"),
  performance_gzip_base64: gzipSync(JSON.stringify({ editor: {} })).toString("base64"),
}

function fakeEnv() {
  const stored = new Map()
  const notified = []
  return {
    stored,
    notified,
    env: {
      FEEDBACK: {
        put: async (key, value) => stored.set(key, value),
        list: async ({ prefix }) => ({
          truncated: false,
          objects: [...stored.keys()].filter((key) => key.startsWith(prefix)).map((key) => ({ key })),
        }),
      },
      DISCORD_FEEDBACK_WEBHOOK: "https://discord.example/webhook",
    },
    fetch: async (url, init) => {
      notified.push(JSON.parse(init.body))
      return new Response("")
    },
  }
}

function post(body) {
  return new Request("https://coollab-art.com/api/feedback", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: typeof body === "string" ? body : JSON.stringify(body),
  })
}

test("a report is stored, and Discord hears only its id, kind, error and message", async () => {
  const fake = fakeEnv()
  globalThis.fetch = fake.fetch
  const response = await handle(post({ ...report, email: "someone@example.com" }), fake.env)
  assert.equal(response.status, 200)
  const { id } = await response.json()
  assert.match(id, /^\d{4}-\d{2}-\d{2}-[0-9a-f]{8}$/)
  assert.ok(fake.stored.has(`${id}/report.json`))
  assert.ok(fake.stored.has(`${id}/log.txt.gz`))
  assert.ok(fake.stored.has(`${id}/performance.json.gz`))
  assert.ok(fake.stored.has(`${id}/project.zip`))
  // The log, the performance report and the project are stored apart, not inside the report.
  for (const field of ["log_gzip_base64", "performance_gzip_base64", "project_zip_base64"]) {
    assert.ok(!fake.stored.get(`${id}/report.json`).includes(field))
  }
  const [message] = fake.notified
  assert.ok(message.content.includes(id))
  assert.ok(!message.content.includes("someone@example.com"))
  assert.deepEqual(message.allowed_mentions, { parse: [] })
})

test("a report about an error tells Discord the error's first line, not its details", async () => {
  const fake = fakeEnv()
  globalThis.fetch = fake.fetch
  const about = "exporting the image: the texture is gone\n  (internal error: this is a bug)\n  backtrace:\n    0: secret_frame"
  const response = await handle(post({ ...report, message: "", about }), fake.env)
  assert.equal(response.status, 200)
  const [message] = fake.notified
  assert.ok(message.content.includes("exporting the image: the texture is gone"))
  assert.ok(!message.content.includes("secret_frame"))
})

test("what the editor does not send is refused", () => {
  assert.equal(validate(report), null)
  assert.ok(validate({ ...report, kind: "praise" }))
  assert.ok(validate({ ...report, message: "   " }))
  assert.equal(validate({ ...report, message: "", about: "an internal error" }), null)
  assert.ok(validate({ ...report, email: "not an email" }))
  assert.ok(validate({ ...report, log_gzip_base64: "not base64!" }))
  assert.ok(validate({ ...report, performance_gzip_base64: "not base64!" }))
  assert.ok(validate({ ...report, project_zip_base64: Buffer.from("not a zip").toString("base64") }))
  assert.ok(validate({ ...report, project: { nodes: [] } }), "a field the editor does not send")
  assert.equal(validate({ ...report, project_zip_base64: undefined, project_omitted_bytes: 31_000_000 }), null)
  assert.ok(validate({ ...report, project_omitted_bytes: "big" }))
  assert.ok(validate({ ...report, project_omitted_bytes: 31_000_000 }), "a project sent and said left out")
  assert.ok(validate({ ...report, kind: "feedback" }), "feedback carries no log")
  assert.ok(validate([]))
})

test("a body that is not JSON, or too big, is refused before anything is stored", async () => {
  const fake = fakeEnv()
  assert.equal((await handle(post("{"), fake.env)).status, 400)
  const huge = new Request("https://coollab-art.com/api/feedback", {
    method: "POST",
    headers: { "Content-Length": String(26 * 1024 * 1024) },
    body: "{}",
  })
  assert.equal((await handle(huge, fake.env)).status, 413)
  assert.equal(fake.stored.size, 0)
})

test("an id sorts by day", () => {
  assert.ok(reportId(new Date("2026-10-18T12:00:00Z")).startsWith("2026-10-18-"))
})

test("a log must be gzip, of a sane size", () => {
  assert.equal(validateGzip(gzipSync("a log")), null)
  assert.ok(validateGzip(Buffer.from("plain text, not gzip")))
  // A trailer claiming 4 GB unpacked.
  const bomb = Buffer.from(gzipSync("a log"))
  bomb.writeUInt32LE(0xffffffff, bomb.length - 4)
  assert.ok(validateGzip(bomb))
})

test("past the day's cap, a report is refused and nothing is stored", async () => {
  const fake = fakeEnv()
  globalThis.fetch = fake.fetch
  const today = new Date().toISOString().slice(0, 10)
  for (let index = 0; index < 300; index++) fake.stored.set(`${today}-${index}/report.json`, "{}")
  const response = await handle(post(report), fake.env)
  assert.equal(response.status, 429)
  assert.equal(fake.stored.size, 300)
})

