import assert from 'node:assert/strict';
import { readdir, readFile, stat } from 'node:fs/promises';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const landingDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const distDir = path.join(landingDir, 'dist');
const indexPath = path.join(distDir, 'index.html');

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

test('static build emits zero JavaScript files in dist/ and zero <script> tags in index.html', async () => {
  const info = await stat(indexPath);
  assert.ok(info.isFile(), 'dist/index.html must exist');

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

  const html = await readFile(indexPath, 'utf8');
  assert.match(html, /<link[^>]+rel="stylesheet"/i, 'index.html must link compiled Tailwind CSS');
  assert.doesNotMatch(html, /<script\b/i, 'index.html must not contain any <script> tags');
});

test('index.html contains all required L-04 content sections', async () => {
  const html = await readFile(indexPath, 'utf8');

  // Hero
  assert.match(html, /<h1\b[^>]*>[\s\S]*Stablecoin payments and AI agent spending controls on Solana\.[\s\S]*<\/h1>/i);

  // TSIX Payments
  assert.match(html, /id="payments"/, 'index.html must contain Payments section');
  assert.match(html, /TSIX Payments/, 'index.html must describe TSIX Payments');
  assert.match(html, /Double-entry ledger/i, 'Payments section must cover ledger');
  assert.match(html, /Standard Webhooks/i, 'Payments section must cover webhooks');

  // TSIX Agent Controls
  assert.match(html, /id="agent-controls"/, 'index.html must contain Agent Controls section');
  assert.match(html, /TSIX Agent Controls/, 'index.html must describe TSIX Agent Controls');
  assert.match(html, /Swig on-chain spending limits/i, 'Agent Controls section must cover Swig limits');
  assert.match(html, /Turnkey HSM/i, 'Agent Controls section must cover Turnkey HSM signing');
  assert.match(html, /MCP server/i, 'Agent Controls section must cover MCP server');

  // How They Connect
  assert.match(html, /id="architecture"/, 'index.html must contain Architecture section');
  assert.match(html, /How They Connect/i, 'Architecture section must include How They Connect');
  assert.match(html, /zero shared database/i, 'Architecture section must state zero shared database');

  // Demo section
  assert.match(html, /id="demo"/, 'index.html must contain Demo section');
  assert.match(html, /Flow A/, 'Demo section must cover Flow A');
  assert.match(html, /Flow B/, 'Demo section must cover Flow B');
  assert.match(html, /Flow C/, 'Demo section must cover Flow C');

  // Docs links
  assert.match(html, /id="docs"/, 'index.html must contain Docs section');
  assert.match(html, /payments\.v1\.yaml/, 'Docs section must link payments OpenAPI contract');
  assert.match(html, /agent-control\.v1\.yaml/, 'Docs section must link agent-control OpenAPI contract');
  assert.match(html, /sdks\/ts/, 'Docs section must link TypeScript SDK');
  assert.match(html, /sdks\/python/, 'Docs section must link Python SDK');
  assert.match(html, /apps\/mcp-server/, 'Docs section must link MCP server');
  assert.match(html, /docs\/adr\/README\.md/, 'Docs section must link ADRs');
  assert.match(html, /https:\/\/github\.com\/dakewamama\/TSIX/, 'Docs section must link GitHub repository');
});

test('index.html meets SEO and accessibility invariants', async () => {
  const html = await readFile(indexPath, 'utf8');

  assert.match(html, /<html lang="en">/i, 'index.html must declare lang="en"');
  assert.match(html, /<meta\s+name="description"\s+content="[^"]{20,}"/i, 'index.html must include meta description');
  assert.match(html, /<meta\s+property="og:title"\s+content="[^"]+"/i, 'index.html must include og:title');
  assert.match(html, /<meta\s+property="og:description"\s+content="[^"]+"/i, 'index.html must include og:description');
  assert.match(html, /<meta\s+property="og:type"\s+content="website"/i, 'index.html must include og:type');

  const h1Matches = html.match(/<h1\b/gi) ?? [];
  assert.equal(h1Matches.length, 1, `Expected exactly one <h1>, found ${h1Matches.length}`);

  assert.match(html, /href="#main-content"[^>]*>[\s\S]*Skip to main content/i, 'index.html must include skip-to-content link');
  assert.match(html, /<header\b/i, 'index.html must include <header> landmark');
  assert.match(html, /<nav\b[^>]*aria-label="Primary"/i, 'index.html must include labeled <nav> landmark');
  assert.match(html, /<main\b[^>]*id="main-content"/i, 'index.html must include <main id="main-content"> landmark');
  assert.match(html, /<footer\b/i, 'index.html must include <footer> landmark');

  const svgTags = html.match(/<svg\b[^>]*>/gi) ?? [];
  assert.ok(svgTags.length >= 2, 'Expected inline SVGs (brand mark and architecture diagram)');
  for (const tag of svgTags) {
    const isHidden = /aria-hidden="true"/i.test(tag);
    const isLabeledImg = /role="img"/i.test(tag) && /aria-label="[^"]+"/i.test(tag);
    assert.ok(
      isHidden || isLabeledImg,
      `Every <svg> must have aria-hidden="true" or role="img" with aria-label: ${tag}`,
    );
  }

  assert.doesNotMatch(html, /\u2014/, 'index.html must not contain em-dashes');
});
