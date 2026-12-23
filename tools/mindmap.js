// Draws docs/assets/mindmap.png and mindmap-dark.png from mindmap.html.
const path = require("path");
const { chromium } = require("playwright");

(async () => {
  const browser = await chromium.launch();
  for (const [look, file] of [["", "mindmap.png"], ["#dark", "mindmap-dark.png"]]) {
    const page = await browser.newPage({ viewport: { width: 1200, height: 600 }, deviceScaleFactor: 2 });
    await page.goto(`file://${path.join(__dirname, "mindmap.html")}${look}`);
    await page.screenshot({ path: path.join(__dirname, "..", "docs", "assets", file), fullPage: true });
  }
  await browser.close();
})();
