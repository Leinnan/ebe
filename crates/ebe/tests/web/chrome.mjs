// node chrome.mjs DIR PAGE [--until TEXT] [--seconds N] [--screenshot FILE.png] [--size WxH]
//                          [--pixels "X,Y X,Y .."] [--visits N]
//
// Serves DIR on a free port, opens PAGE from it in headless Chrome, and prints what the page
// writes to the console, a line each, until a line is TEXT (`done` unless said otherwise).
// Then, with --pixels, prints the colour the page's canvas shows at each place, counted from
// the canvas's corner, as `pixel X,Y: R G B`; and with --screenshot, saves what the page
// shows. With --visits the page is opened that many times, one after another in the same
// browser, each until its line: what a page keeps in the browser's storage is there on the
// next visit. Ends with status 1 when the line has not come in N seconds (30), and with 2
// when Chrome cannot be started.
//
// Chrome is the one `CHROME` names, or the usual one of the system. For tests of what node
// does not have: WebGPU, a canvas, the browser's event loop. Needs node 22 (its WebSocket).
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { extname, join, normalize } from 'node:path';
import { inflateSync } from 'node:zlib';

const args = process.argv.slice(2);
const [dir, page] = args;
const option = (name, fallback) => {
  const at = args.indexOf(name);
  return at < 0 ? fallback : args[at + 1];
};
const until = option('--until', 'done');
const seconds = Number(option('--seconds', '30'));
const screenshot = option('--screenshot', '');
const pixels = option('--pixels', '');
const visits = Number(option('--visits', '1'));
const [width, height] = option('--size', '800x600').split('x').map(Number);

const types = { '.html': 'text/html', '.js': 'text/javascript', '.wasm': 'application/wasm', '.png': 'image/png' };
const server = createServer((request, response) => {
  const path = join(dir, normalize(decodeURIComponent(new URL(request.url, 'http://x').pathname)));
  if (!path.startsWith(dir) || !existsSync(path)) {
    response.writeHead(404).end();
    return;
  }
  // cross-origin isolated, as `ebe run` serves a page, so that a build with threads gets
  // shared memory
  response
    .writeHead(200, {
      'Content-Type': types[extname(path)] ?? 'application/octet-stream',
      'Cross-Origin-Opener-Policy': 'same-origin',
      'Cross-Origin-Embedder-Policy': 'require-corp',
    })
    .end(readFileSync(path));
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const url = `http://127.0.0.1:${server.address().port}/${page}`;

const candidates = [
  process.env.CHROME,
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  '/Applications/Chromium.app/Contents/MacOS/Chromium',
  '/usr/bin/google-chrome',
  '/usr/bin/chromium',
  '/usr/bin/chromium-browser',
  'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
].filter(Boolean);
const binary = candidates.find((path) => existsSync(path));
if (!binary) {
  console.error('no Chrome found: set CHROME to its program');
  process.exit(2);
}
const profile = mkdtempSync(join(tmpdir(), 'ebe-chrome-'));
const chrome = spawn(
  binary,
  [
    '--headless=new',
    '--remote-debugging-port=0',
    `--user-data-dir=${profile}`,
    '--enable-unsafe-webgpu',
    '--ignore-gpu-blocklist',
    `--window-size=${width},${height}`,
    '--no-first-run',
    '--no-default-browser-check',
    'about:blank',
  ],
  { stdio: 'ignore' },
);
const finish = (status) => {
  chrome.kill();
  server.close();
  try {
    rmSync(profile, { recursive: true, force: true, maxRetries: 5 });
  } catch {}
  process.exit(status);
};
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

// Chrome writes the port it took, then the path of its own socket, into its profile
let port = 0;
for (let i = 0; i < 100 && !port; i++) {
  await sleep(100);
  try {
    port = Number(readFileSync(join(profile, 'DevToolsActivePort'), 'utf8').split('\n')[0]);
  } catch {}
}
if (!port) {
  console.error('Chrome did not start');
  finish(2);
}
const target = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: 'PUT' })).json();
const socket = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((resolve) => socket.addEventListener('open', resolve));

let id = 0;
const pending = new Map();
const send = (method, params = {}) =>
  new Promise((resolve) => {
    id += 1;
    pending.set(id, resolve);
    socket.send(JSON.stringify({ id, method, params }));
  });
let seen = () => {};
socket.addEventListener('message', (event) => {
  const message = JSON.parse(event.data);
  if (message.id && pending.has(message.id)) {
    pending.get(message.id)(message.result);
    pending.delete(message.id);
  }
  if (message.method === 'Runtime.consoleAPICalled') {
    const line = message.params.args.map((a) => a.value ?? a.description).join(' ');
    console.log(line);
    if (line === until) seen(true);
  }
  if (message.method === 'Runtime.exceptionThrown') {
    const details = message.params.exceptionDetails;
    console.log(`EXCEPTION ${details.text} ${details.exception?.description ?? ''}`);
  }
});
await send('Runtime.enable');
await send('Page.enable');
await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
let ok = true;
for (let visit = 0; visit < visits && ok; visit++) {
  // what the page before asked the browser to keep is written in the background
  if (visit > 0) await sleep(500);
  const reached = new Promise((resolve) => {
    seen = resolve;
  });
  await send('Page.navigate', { url });
  ok = await Promise.race([reached, sleep(seconds * 1000).then(() => false)]);
}
if (ok && pixels) {
  // each texel is a screenshot of one pixel, which no PNG filter changes
  const found = await send('Runtime.evaluate', {
    expression: "JSON.stringify(document.querySelector('canvas').getBoundingClientRect())",
    returnByValue: true,
  });
  const canvas = JSON.parse(found.result.value);
  for (const place of pixels.split(' ')) {
    const [x, y] = place.split(',').map(Number);
    const shot = await send('Page.captureScreenshot', { format: 'png', clip: { x: canvas.x + x, y: canvas.y + y, width: 1, height: 1, scale: 1 } });
    const png = Buffer.from(shot.data, 'base64');
    const data = [];
    for (let at = 8; at < png.length; ) {
      const size = png.readUInt32BE(at);
      if (png.toString('latin1', at + 4, at + 8) === 'IDAT') data.push(png.subarray(at + 8, at + 8 + size));
      at += 12 + size;
    }
    const [, r, g, b] = inflateSync(Buffer.concat(data));
    console.log(`pixel ${x},${y}: ${r} ${g} ${b}`);
  }
}
if (screenshot) {
  const shot = await send('Page.captureScreenshot', { format: 'png' });
  writeFileSync(screenshot, Buffer.from(shot.data, 'base64'));
}
if (!ok) console.error(`the page did not print \`${until}\` in ${seconds} seconds`);
socket.close();
finish(ok ? 0 : 1);
