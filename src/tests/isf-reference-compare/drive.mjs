// Renders every Coollab ISF test shader through the reference JS implementation
// (interactive-shader-format-js, macro expansion fixed in harness.html) and saves
// PNGs named exactly like Coollab's reference images, so the tests app can compare
// by temporarily copying them into `refs/` (see README.md for the workflow).
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import puppeteer from 'puppeteer';
import { PNG } from 'pngjs';

const here = path.dirname(fileURLToPath(import.meta.url));
// This tool lives at src/tests/isf-reference-compare/, so the shaders are
// one level up in src/.
const isfRoot = path.join(here, '..', 'src', 'isf_tests');
const outDir = path.join(here, 'out');
const WIDTH = 128;
const HEIGHT = 96;
const TIMESTEP = 1 / 60;
const DATE = [2026, 1, 15, 43200]; // matches TEST_DATE (test_inputs.rs)
const TEST_IMAGE = path.join(isfRoot, 'isf_test_image.png');
const END_IMAGE = path.join(here, '..', 'test-images', 'test_pattern_horizontal.png');

// Mirrors the Rust harness (`src/isf_tests/mod.rs`), which feeds the picture to
// the input playing a transition's "to" role - and the ISF importer, which gives
// that role to `endImage` when `startImage` and a float `progress` come with it.
// The two must agree or every transition comparison is meaningless.
function isTransitionTo(input, inputs) {
  const has = (name, type) => inputs.some((other) => other.NAME === name && other.TYPE === type);
  return (
    input.NAME === 'endImage' &&
    has('startImage', 'image') &&
    has('endImage', 'image') &&
    has('progress', 'float')
  );
}

function testImageFor(input, inputs) {
  return isTransitionTo(input, inputs) ? END_IMAGE : TEST_IMAGE;
}

fs.mkdirSync(outDir, { recursive: true });

// Configs are JSON5; they are trusted local files, so evaluating them is fine.
// Only a folder-form test has one (`<test>/config.json5`); a single-file test
// gets the single default variant. Mirrors `load_variants` in the Rust runner,
// including its empty-array fallback.
function loadConfig(configPath) {
  if (!configPath || !fs.existsSync(configPath)) return [{}];
  const text = fs.readFileSync(configPath, 'utf8');
  const variants = new Function(`return (${text});`)();
  return variants.length ? variants : [{}];
}

// Mirrors `TestDef::ref_file_stem` in the Rust runner - the two must produce
// identical names or the comparison silently misses files. The kind and group
// are directory levels (`isf/<group>/<stem>.png`, mirroring `TestDef::ref_dir`),
// not part of the name.
function refFileName(testName, variantName, variantIndex, variantCount, frame, frames) {
  let res = testName;
  if (variantName) res += `-${variantName}`;
  else if (variantCount > 1) res += `-variant${variantIndex}`;
  if (!(frames.length === 1 && frames[0] === 0)) {
    // Left-padded to the max frame's digit count, like the Rust runner.
    const digits = String(Math.max(...frames)).length;
    res += `-frame${String(frame).padStart(digits, '0')}`;
  }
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
// cross-platform determinism and can't run there. texture2DRect is desktop-only, and
// so are texelFetch and textureGather (GLSL 1.30 and 4.00).
function webgl1Incompatible(source) {
  if (/\buint\b|\buvec2\b|floatBitsToUint/.test(source)) return 'uses uint (GLSL ES 1.00 cannot)';
  if (/texture2DRect/.test(source)) return 'uses texture2DRect (desktop-only)';
  if (/\btexelFetch|\btextureGather/.test(source)) return 'uses texelFetch or textureGather (desktop-only)';
  return null;
}

function collectImages(fsPath, isfJson) {
  const images = {};
  const inputs = isfJson.INPUTS || [];
  for (const input of inputs) {
    if (input.TYPE === 'image') images[input.NAME] = dataUrl(testImageFor(input, inputs));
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

// Mirrors `test_discovery`'s layout: every directory under the kind root is a
// group; a single-file test is `<group>/<name>.fs`, a folder-form test is
// `<group>/<name>/shader.fs` (+ `shader.vs`, `config.json5`).
const shaderFiles = [];
for (const groupEntry of fs.readdirSync(isfRoot, { withFileTypes: true })) {
  if (!groupEntry.isDirectory()) continue; // files at the root are shared assets
  const group = groupEntry.name;
  for (const entry of fs.readdirSync(path.join(isfRoot, group), { withFileTypes: true })) {
    const entryPath = path.join(isfRoot, group, entry.name);
    if (entry.name.endsWith('.fs')) {
      shaderFiles.push({
        group,
        testName: entry.name.replace(/\.fs$/, ''),
        fsPath: entryPath,
        vsPath: entryPath.replace(/\.fs$/, '.vs'),
        configPath: null,
      });
    } else if (entry.isDirectory() && fs.existsSync(path.join(entryPath, 'shader.fs'))) {
      shaderFiles.push({
        group,
        testName: entry.name,
        fsPath: path.join(entryPath, 'shader.fs'),
        vsPath: path.join(entryPath, 'shader.vs'),
        configPath: path.join(entryPath, 'config.json5'),
      });
    }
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

for (const { group, testName, fsPath, vsPath, configPath } of shaderFiles) {
  if (only.length && !only.includes(testName)) continue;
  // Same layout as `refs/`, so `cp -r out/isf ../refs/` stands the set in.
  const groupDir = path.join(outDir, 'isf', group);
  fs.mkdirSync(groupDir, { recursive: true });
  let fsSource = fs.readFileSync(fsPath, 'utf8');
  const vsSource = fs.existsSync(vsPath) ? fs.readFileSync(vsPath, 'utf8') : undefined;

  let variants;
  let isfJson;
  let images;
  try {
    const incompatible = webgl1Incompatible(fsSource + (vsSource || ''));
    if (incompatible) throw new Error(`skip: ${incompatible}`);
    variants = loadConfig(configPath);
    isfJson = parseIsfJson(fsSource);
    fsSource = normalizeIsfSource(fsSource, isfJson);
    images = collectImages(fsPath, isfJson);
  } catch (e) {
    (e.message.startsWith('skip:') ? skipped : failed).push(`${testName}: ${e.message}`);
    continue;
  }

  // Config variable keys are labels (or names); the shader uniform wants the NAME.
  const inputNameByKey = {};
  for (const input of isfJson.INPUTS || []) {
    inputNameByKey[input.NAME] = input.NAME;
    if (input.LABEL) inputNameByKey[input.LABEL] = input.NAME;
  }

  for (let variantIndex = 0; variantIndex < variants.length; variantIndex++) {
    const variant = variants[variantIndex];
    const frames = variant.frames || [0];
    const variables = {};
    for (const [key, value] of Object.entries(variant.variables || {})) {
      const name = inputNameByKey[key];
      if (!name) {
        failed.push(`${testName} variant ${variantIndex}: unknown variable '${key}'`);
        continue;
      }
      variables[name] = value;
    }
    try {
      const result = await page.evaluate(
        (payload) => window.renderIsfVariant(payload),
        {
          fs: fsSource,
          vs: vsSource,
          width: variant.width || WIDTH,
          height: variant.height || HEIGHT,
          frames,
          variables,
          images,
          timestep: TIMESTEP,
          date: DATE,
        },
      );
      for (const [frame, base64] of Object.entries(result.frames)) {
        const name = refFileName(
          testName, variant.name, variantIndex, variants.length, Number(frame), frames);
        savePng(path.join(groupDir, `${name}.png`), base64,
          variant.width || WIDTH, variant.height || HEIGHT);
        rendered.push(`isf/${group}/${name}`);
      }
      for (const line of result.log) console.log(`  [${testName}] ${line}`);
    } catch (e) {
      failed.push(`${testName} variant ${variantIndex}: ${e.message.split('\n')[0]}`);
    }
  }
}

await browser.close();
console.log(`\nrendered ${rendered.length} reference images into ${outDir}`);
if (skipped.length) console.log(`skipped:\n  ${skipped.join('\n  ')}`);
if (failed.length) console.log(`failed:\n  ${failed.join('\n  ')}`);
