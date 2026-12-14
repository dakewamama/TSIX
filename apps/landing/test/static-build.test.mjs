import assert from 'node:assert/strict';
import { readdir, readFile, stat } from 'node:fs/promises';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const landingDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const distDir = path.join(landingDir, 'dist');

async function walkFiles(dir) {
  const entries = await readdir(dir, { withFileTypes: true });
  const files = [];
  for (const entry of entries) {
    const fullPath = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      files.push(...(await walkFiles(fullPath)));
    } else if (entry.isFile()) {
      files.push(fullPath);
    }
  }
  return files;
}

test('static build emits dist/index.html with semantic TSIX shell and CSS', async () => {
  const indexPath = path.join(distDir, 'index.html');
  const info = await stat(indexPath);
  assert.ok(info.isFile(), 'dist/index.html must exist');

  const html = await readFile(indexPath, 'utf8');
  assert.match(html, /<html lang="en">/i, 'index.html must declare lang="en"');
  assert.match(html, /<main\b/i, 'index.html must contain a <main> landmark');
  assert.match(html, /TSIX Payments/, 'index.html must describe TSIX Payments');
  assert.match(html, /TSIX Agent Controls/, 'index.html must describe TSIX Agent Controls');
  assert.match(html, /<link[^>]+rel="stylesheet"/i, 'index.html must link compiled Tailwind CSS');
  assert.doesNotMatch(html, /<script\b/i, 'index.html must not contain any <script> tags');
});

test('static build emits zero JavaScript files anywhere in dist/', async () => {
  const files = await walkFiles(distDir);
  assert.ok(files.length > 0, 'dist/ must contain built files');

  const jsFiles = files
    .map((f) => path.relative(distDir, f))
    .filter((rel) => /\.(m?js|cjs)$/i.test(rel));

  assert.deepEqual(jsFiles, [], `Expected zero JS files in dist/, found: ${jsFiles.join(', ')}`);

  const cssFiles = files
    .map((f) => path.relative(distDir, f))
    .filter((rel) => /\.css$/i.test(rel));

  assert.ok(cssFiles.length > 0, 'Expected at least one compiled CSS file in dist/');
});
