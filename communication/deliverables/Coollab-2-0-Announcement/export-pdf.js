// Exports coollab-360.html to coollab-360.pdf using headless Chrome.
// Run: node export-pdf.js

const puppeteer = require("puppeteer-core")
const path = require("path")
const fs = require("fs")

const HTML_PATH = path.resolve(__dirname, "coollab-360.html")
const PDF_PATH = path.resolve(__dirname, "coollab-360.pdf")

function findChrome() {
  const candidates = [
    "C:/Program Files/BraveSoftware/Brave-Browser/Application/brave.exe",
    (process.env.LOCALAPPDATA || "") +
      "/BraveSoftware/Brave-Browser/Application/brave.exe",
    "C:/Program Files/Google/Chrome/Application/chrome.exe",
    "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
    (process.env.LOCALAPPDATA || "") + "/Google/Chrome/Application/chrome.exe",
    "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
    "C:/Program Files/Microsoft/Edge/Application/msedge.exe",
  ]
  for (const p of candidates) {
    if (p && fs.existsSync(p)) return p
  }
  throw new Error(
    "No Chromium-based browser (Brave/Chrome/Edge) found in standard locations.",
  )
}

;(async () => {
  const executablePath = findChrome()
  console.log("Using:", executablePath)

  const browser = await puppeteer.launch({
    executablePath,
    headless: "new",
    args: ["--allow-file-access-from-files", "--disable-web-security"],
  })

  const page = await browser.newPage()

  // Set viewport to match the target PDF width (290mm) BEFORE loading,
  // otherwise the page lays out in the default 800px viewport and our
  // height measurements would be totally off.
  const PAGE_WIDTH_MM = 290
  const pxPerMm = 96 / 25.4
  const viewportWidthPx = Math.ceil(PAGE_WIDTH_MM * pxPerMm)
  await page.setViewport({ width: viewportWidthPx, height: 1200 })

  const fileUrl = "file:///" + HTML_PATH.replace(/\\/g, "/")
  console.log("Loading:", fileUrl)

  await page.goto(fileUrl, { waitUntil: "networkidle0", timeout: 60000 })

  // Wait for web fonts to be ready (Inter, Space Grotesk via Google Fonts)
  await page.evaluate(() => document.fonts.ready)

  // Emulate print so the PDF render matches what we measure
  await page.emulateMediaType("print")
  await new Promise((resolve) => setTimeout(resolve, 500))

  // Measure the body's actual rendered height at the 290mm viewport width.
  const measurements = await page.evaluate(() => {
    const body = document.body
    return {
      offsetHeight: body.offsetHeight,
      scrollHeight: body.scrollHeight,
      docScrollHeight: document.documentElement.scrollHeight,
    }
  })
  console.log("Measurements (CSS px):", measurements)

  // Use the largest measurement to be safe (sometimes scroll/offset differ)
  const heightPx = Math.max(
    measurements.offsetHeight,
    measurements.scrollHeight,
    measurements.docScrollHeight,
  )
  const heightMm = (heightPx / 96) * 25.4

  await page.pdf({
    path: PDF_PATH,
    printBackground: true, // keeps backgrounds, gradients, shadows
    width: "290mm",
    height: `${heightMm.toFixed(2)}mm`,
    margin: { top: 0, right: 0, bottom: 0, left: 0 },
  })

  console.log(`Page size: 290mm × ${heightMm.toFixed(1)}mm`)

  await browser.close()

  const size = fs.statSync(PDF_PATH).size
  console.log(`PDF saved: ${PDF_PATH} (${(size / 1024).toFixed(0)} KB)`)
})().catch((err) => {
  console.error("Export failed:", err)
  process.exit(1)
})
