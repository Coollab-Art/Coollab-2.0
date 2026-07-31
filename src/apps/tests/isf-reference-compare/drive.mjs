// Renders every Coollab ISF test shader through the reference JS implementation
// (interactive-shader-format-js, macro expansion fixed in harness.html) and saves
// PNGs named exactly like Coollab's reference images, so the tests app can compare
// with `cargo run -p tests -- --kind isf --refs <out dir>`.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import puppeteer from 'puppeteer';
import { PNG } from 'pngjs';

const here = path.dirname(fileURLToPath(import.meta.url));
// This tool lives at src/apps/tests/isf-reference-compare/, so the shaders are
// one level up in src/.
const isfRoot = path.join(here, '..', 'src', 'isf_tests');
const outDir = path.join(here, 'out');
const WIDTH = 128;
const HEIGHT = 96;
const TIMESTEP = 1 / 60;
const DATE = [2026, 1, 15, 43200]; // matches build_test_blackboard's locked date
const TEST_IMAGE = path.join(isfRoot, 'isf_test_image.png');

fs.mkdirSync(outDir, { recursive: true });

// Sidecars are JSON5; they are trusted local files, so evaluating them is fine.
function loadSidecar(fsPath) {
  const sidecarPath = fsPath.replace(/\.fs$/, '.json5');
  if (!fs.existsSync(sidecarPath)) return [{}];
  const text = fs.readFileSync(sidecarPath, 'utf8');
  return new Function(`return (${text});`)();
}

function refFileName(file, folder, caseName, caseIndex, caseCount, frame, frames) {
  let res = file;
  if (caseName) res += `-${caseName}`;
  else if (caseCount > 1) res += `-case${caseIndex}`;
  if (!(frames.length === 1 && frames[0] === 0)) res += `-frame${frame}`;
  res += `-isf-${folder}`;
  return res;
}

function dataUrl(filePath) {
  const ext = path.extname(filePath).toLowerCase().replace('.', '');
  const mime = ext === 'jpg' ? 'jpeg' : ext;
  return `data:image/${mime};base64,${fs.readFileSync(filePath).toString('base64')}`;
}

function parseIsfJson(source) {
  const match = source.match(/\/\*\s*(\{[\s\S]*?\})\s*\*\//);
  if (!match) throw new Error('No ISF JSON block');
  return new Function(`return (${match[1]});`)();
}

// Rebuild the ISF JSON block so the JS lib copes: it crashes on a missing INPUTS
// key, and it declares IMPORTED images as uniforms without creating their texture
// objects (only INPUTS get those) - so imported images are folded into INPUTS and
// fed by the driver like any other image input.
function normalizeIsfSource(source, isfJson) {
  const importedAsInputs = Object.keys(isfJson.IMPORTED || {}).map(
    (name) => ({ NAME: name, TYPE: 'image' }));
  const normalized = {
    ...isfJson,
    INPUTS: [...(isfJson.INPUTS || []), ...importedAsInputs],
  };
  delete normalized.IMPORTED;
  return source.replace(/\/\*\s*\{[\s\S]*?\}\s*\*\//, () => `/*${JSON.stringify(normalized)}*/`);
}

// GLSL ES 1.00 (WebGL1, what the reference JS implementation targets) has no
// uint / bit operations; several of our test shaders use integer hashes for
// cross-platform determinism and can't run there. texture2DRect is desktop-only.
function webgl1Incompatible(source) {
  if (/\buint\b|\buvec2\b|floatBitsToUint/.test(source)) return 'uses uint (GLSL ES 1.00 cannot)';
  if (/texture2DRect/.test(source)) return 'uses texture2DRect (desktop-only)';
  return null;
}

function collectImages(fsPath, isfJson) {
  const images = {};
  for (const input of isfJson.INPUTS || []) {
    if (input.TYPE === 'image') images[input.NAME] = dataUrl(TEST_IMAGE);
    if (input.TYPE === 'audio' || input.TYPE === 'audioFFT') {
      throw new Error('skip: audio input');
    }
  }
  for (const [name, desc] of Object.entries(isfJson.IMPORTED || {})) {
    const imgPath = path.resolve(path.dirname(fsPath), desc.PATH);
    if (/\.tiff?$/i.test(imgPath)) throw new Error('skip: TIFF import (browser cannot decode)');
    images[name] = dataUrl(imgPath);
  }
  return images;
}

function savePng(outPath, base64Rgba, width, height) {
  const raw = Buffer.from(base64Rgba, 'base64');
  const png = new PNG({ width, height });
  // GL readPixels rows are bottom-up; PNG wants top-down.
  for (let y = 0; y < height; y++) {
    raw.copy(png.data, y * width * 4, (height - 1 - y) * width * 4, (height - y) * width * 4);
  }
  fs.writeFileSync(outPath, PNG.sync.write(png));
}

const shaderFiles = [];
for (const folder of ['atomic', 'complex']) {
  for (const entry of fs.readdirSync(path.join(isfRoot, folder))) {
    if (entry.endsWith('.fs')) shaderFiles.push({ folder, file: entry.replace(/\.fs$/, '') });
  }
}

const only = process.argv.slice(2); // optional test-name filters
const browser = await puppeteer.launch({
  headless: 'new',
  args: ['--enable-unsafe-swiftshader'],
});
const page = await browser.newPage();
page.on('console', (msg) => {
  if (msg.type() === 'error') console.log(`  [page] ${msg.text()}`);
});
await page.goto(pathToFileURL(path.join(here, 'harness.html')).href);
await page.waitForFunction('window.__harnessReady === true');

const skipped = [];
const rendered = [];
const failed = [];

for (const { folder, file } of shaderFiles) {
  if (only.length && !only.includes(file)) continue;
  const fsPath = path.join(isfRoot, folder, `${file}.fs`);
  const vsPath = path.join(isfRoot, folder, `${file}.vs`);
  let fsSource = fs.readFileSync(fsPath, 'utf8');
  const vsSource = fs.existsSync(vsPath) ? fs.readFileSync(vsPath, 'utf8') : undefined;

  let cases;
  let isfJson;
  let images;
  try {
    const incompatible = webgl1Incompatible(fsSource + (vsSource || ''));
    if (incompatible) throw new Error(`skip: ${incompatible}`);
    cases = loadSidecar(fsPath);
    isfJson = parseIsfJson(fsSource);
    fsSource = normalizeIsfSource(fsSource, isfJson);
    images = collectImages(fsPath, isfJson);
  } catch (e) {
    (e.message.startsWith('skip:') ? skipped : failed).push(`${file}: ${e.message}`);
    continue;
  }

  // Sidecar variable keys are labels (or names); the shader uniform wants the NAME.
  const inputNameByKey = {};
  for (const input of isfJson.INPUTS || []) {
    inputNameByKey[input.NAME] = input.NAME;
    if (input.LABEL) inputNameByKey[input.LABEL] = input.NAME;
  }

  for (let caseIndex = 0; caseIndex < cases.length; caseIndex++) {
    const testCase = cases[caseIndex];
    const frames = testCase.frames || [0];
    const variables = {};
    for (const [key, value] of Object.entries(testCase.variables || {})) {
      const name = inputNameByKey[key];
      if (!name) {
        failed.push(`${file} case ${caseIndex}: unknown variable '${key}'`);
        continue;
      }
      variables[name] = value;
    }
    try {
      const result = await page.evaluate(
        (payload) => window.renderIsfCase(payload),
        {
          fs: fsSource,
          vs: vsSource,
          width: testCase.width || WIDTH,
          height: testCase.height || HEIGHT,
          frames,
          variables,
          images,
          timestep: TIMESTEP,
          date: DATE,
        },
      );
      for (const [frame, base64] of Object.entries(result.frames)) {
        const name = refFileName(
          file, folder, testCase.name, caseIndex, cases.length, Number(frame), frames);
        savePng(path.join(outDir, `${name}.png`), base64,
          testCase.width || WIDTH, testCase.height || HEIGHT);
        rendered.push(name);
      }
      for (const line of result.log) console.log(`  [${file}] ${line}`);
    } catch (e) {
      failed.push(`${file} case ${caseIndex}: ${e.message.split('\n')[0]}`);
    }
  }
}

await browser.close();
console.log(`\nrendered ${rendered.length} reference images into ${outDir}`);
if (skipped.length) console.log(`skipped:\n  ${skipped.join('\n  ')}`);
if (failed.length) console.log(`failed:\n  ${failed.join('\n  ')}`);
