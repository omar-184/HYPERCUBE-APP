const { chromium } = require('playwright');
(async () => { const b = await chromium.launch(); const p = await b.newPage();
 for (const n of process.argv.slice(3)) { await p.goto('file://' + process.argv[2] + '/' + n + '.html'); await p.pdf({ path: (process.env.OUT || 'set') + '/' + n + '.pdf', format: 'A4', printBackground: true }); }
 await b.close(); })();
