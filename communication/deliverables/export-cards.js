// Shared utility: exports the social cards of any deliverable to PNG.
//
//   node communication/deliverables/export-cards.js 2-Some-Deliverable
//   node ../export-cards.js                          # from inside a deliverable folder
//
// Renders every `.card-square` in that folder's `cards.html` into `cards/`, one
// 1080x1080 PNG each, named after the section's `data-name` attribute.
// Exits non-zero if any card's content overflows its padding box - the cards are
// fixed-size with `overflow: hidden`, so clipping is otherwise invisible.
//
// Needs `npm install` once in communication/deliverables/ (puppeteer-core), plus a
// downloaded Chrome (`npx puppeteer browsers install chrome`).

const fs = require("fs")
const path = require("path")

// A bare folder name is taken as a sibling deliverable, so you can write
// `export-cards.js 2-Foo` from anywhere.
const arg = process.argv[2] || process.cwd()
const DELIVERABLE = path.isAbsolute(arg) || arg.includes("/") || arg.includes("\\")
  ? path.resolve(arg)
  : path.join(__dirname, arg)
const HTML = path.join(DELIVERABLE, "cards.html")
const OUT = path.join(DELIVERABLE, "cards")

if (!fs.existsSync(HTML)) {
  console.error("No cards.html in " + DELIVERABLE + "\nPass the deliverable folder as an argument.")
  process.exit(1)
}

let puppeteer
try {
  puppeteer = require("puppeteer-core")
} catch {
  console.error("puppeteer-core not found. Run `npm install` in " + __dirname)
  process.exit(1)
}

// Newest locally downloaded Chrome from the puppeteer cache.
function findChrome() {
  const root = path.join(process.env.USERPROFILE || process.env.HOME, ".cache/puppeteer/chrome")
  if (!fs.existsSync(root)) return null
  const build = fs.readdirSync(root).sort().pop()
  if (!build) return null
  for (const exe of [
    "chrome-win64/chrome.exe",
    "chrome-linux64/chrome",
    "chrome-mac-x64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
  ]) {
    const candidate = path.join(root, build, exe)
    if (fs.existsSync(candidate)) return candidate
  }
  return null
}

;(async () => {
  const executablePath = findChrome()
  if (!executablePath) {
    console.error("No Chrome in the puppeteer cache. Run `npx puppeteer browsers install chrome`.")
    process.exit(1)
  }
  fs.mkdirSync(OUT, { recursive: true })

  const browser = await puppeteer.launch({ executablePath, args: ["--no-sandbox"] })
  const page = await browser.newPage()
  // deviceScaleFactor 1 - the cards are authored at their export size.
  await page.setViewport({ width: 1200, height: 1200, deviceScaleFactor: 1 })
  // file:// so relative paths into website/static/ resolve straight off disk.
  await page.goto("file://" + HTML.replace(/\\/g, "/"), { waitUntil: "networkidle0" })

  const cards = await page.evaluate(() =>
    [...document.querySelectorAll(".card-square")].map((card, i) => {
      const box = card.getBoundingClientRect()
      const cs = getComputedStyle(card)
      const padX = parseFloat(cs.paddingLeft)
      const padBottom = parseFloat(cs.paddingBottom)
      const clipped = [...card.querySelectorAll("*")]
        .filter((el) => {
          const r = el.getBoundingClientRect()
          if (!r.width && !r.height) return false
          return r.right - (box.right - padX) > 1 || r.bottom - (box.bottom - padBottom) > 1
        })
        .map((el) => (el.textContent || el.tagName).trim().slice(0, 40))
      return { name: card.dataset.name || "card-" + (i + 1), clipped }
    })
  )

  const handles = await page.$$(".card-square")
  let clipped = 0
  for (let i = 0; i < handles.length; i++) {
    const { name, clipped: problems } = cards[i]
    await handles[i].screenshot({ path: path.join(OUT, name + ".png") })
    if (problems.length) {
      clipped++
      console.log("  ** " + name + ".png OVERFLOWS: " + problems.join(" | "))
    } else {
      console.log("  ok  " + name + ".png")
    }
  }

  await browser.close()
  console.log(
    "\n" + handles.length + " cards -> " + path.relative(process.cwd(), OUT) +
      (clipped ? "\n" + clipped + " card(s) clipped - fix before posting!" : "")
  )
  process.exit(clipped ? 1 : 0)
})()
