// Renders the dashboard at Boox Note 3 resolution (1404×1872).
// Usage: cargo run -- --demo render /tmp/d.html --at 2026-11-17T10:40
//        node docs/screenshot.js /tmp/d.html docs/screenshot.png
const { chromium } = require('playwright');
(async () => {
  const [, , input, out] = process.argv;
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 702, height: 936 }, deviceScaleFactor: 2 });
  await page.goto('file://' + require('path').resolve(input) + '?at=preview');
  await page.screenshot({ path: out });
  await browser.close();
})();
