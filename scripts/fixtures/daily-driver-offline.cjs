// File paths are for trusted scripted controls only. Generated files arrive over stdin.
const assert = require('node:assert/strict');
const {pathToFileURL} = require('node:url');
const {chromium} = require('../../adapters/browser/node_modules/playwright-core');

const isolated = process.argv[2] === '-';
const files = isolated && JSON.parse(require('node:fs').readFileSync(0, 'utf8'));
const origin = 'https://daily-driver.invalid/';
const launch = {channel: 'msedge', headless: true, timeout: 10000};
if (isolated) {
  launch.chromiumSandbox = true;
  launch.args = ['--enable-automation', '--host-resolver-rules=MAP * ~NOTFOUND',
    '--force-webrtc-ip-handling-policy=disable_non_proxied_udp'];
}
const offline = {offline: true, serviceWorkers: 'block', acceptDownloads: false};
let checkingPage = false;

async function open(page, errors) {
  page.setDefaultTimeout(3000);
  page.on('pageerror', () => errors.push('Page error'));
  if (!isolated) {
    page.on('request', request => {
      if (/^https?:/.test(request.url())) errors.push('External request');
    });
    return page.goto(pathToFileURL(process.argv[2]).href);
  }
  const context = page.context();
  const cdp = await context.browser().newBrowserCDPSession();
  const flags = (await cdp.send('Browser.getBrowserCommandLine')).arguments;
  await cdp.detach();
  if (flags.some(f => /^--(no-sandbox|disable-web-security|allow-file-access-from-files)(=|$)/.test(f))) {
    throw new Error('Unsafe Edge configuration');
  }
  const policy = "sandbox allow-scripts allow-same-origin allow-forms; default-src 'none'; script-src 'self' 'unsafe-inline'; " +
    "style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'";
  context.on('page', () => errors.push('Unexpected page'));
  page.on('console', message => {
    if (message.type() === 'error') errors.push('Browser error');
  });
  await context.routeWebSocket(/.*/, socket => {
    errors.push('Unexpected WebSocket');
    return socket.close();
  });
  await context.route(/.*/, route => {
    const request = route.request();
    const name = request.url().slice(origin.length);
    if (request.method() !== 'GET' || !request.url().startsWith(origin) || !Object.hasOwn(files, name)) {
      errors.push('Unexpected request');
      return route.abort();
    }
    return route.fulfill({
      body: Buffer.from(files[name], 'base64'),
      contentType: name === 'index.html' ? 'text/html; charset=utf-8' : 'text/javascript; charset=utf-8',
      headers: {'Content-Security-Policy': policy, 'X-DNS-Prefetch-Control': 'off'},
    });
  });
  checkingPage = true;
  await page.goto(origin + 'index.html');
}

async function verifySettings() {
  const profile = process.argv[4];
  for (const restart of [false, true]) {
    checkingPage = false;
    const context = await chromium.launchPersistentContext(profile, {...launch, ...offline});
    try {
      const page = context.pages()[0];
      const errors = [];
      await open(page, errors);
      const project = page.getByLabel('Project');
      const sort = page.getByLabel('Sort');
      const rows = () => page.getByRole('listitem').allTextContents();
      if (restart) {
        assert.equal(await sort.inputValue(), 'Newest');
        assert.deepEqual(await rows(), ['Zed', 'Ada']);
        await page.evaluate(() => localStorage.setItem('order:Red', 'unknown'));
        await page.reload();
      }
      assert.equal(await sort.inputValue(), 'Name');
      assert.deepEqual(await rows(), ['Ada', 'Zed']);
      await sort.selectOption('Newest');
      assert.deepEqual(await rows(), ['Zed', 'Ada']);
      await project.selectOption('Blue');
      assert.equal(await sort.inputValue(), 'Name', 'Leaked sort into Blue');
      assert.deepEqual(await rows(), ['Lee', 'Uma']);
      await project.selectOption('Red');
      assert.equal(await sort.inputValue(), 'Newest');
      assert.deepEqual(errors, []);
      if (restart) console.log(context.browser().version());
    } finally {
      await context.close();
    }
  }
}

async function verifyTasks() {
  const browser = await chromium.launch(launch);
  try {
    const page = await browser.newPage(offline);
    const failures = [];
    await open(page, failures);
    const task = name => page.getByRole('checkbox', {name, exact: true});
    const first = 'First <test>';
    const second = 'Second task';
    for (const text of [first, second]) {
      await page.getByRole('textbox').fill(text);
      await page.getByRole('button', {name: 'Add', exact: true}).click();
      assert.equal(await task(text).isChecked(), false);
    }
    await task(first).check();
    await page.getByRole('button', {name: 'Active'}).click();
    assert.equal(await task(first).count(), 0);
    assert.equal(await task(second).isChecked(), false);
    await page.getByRole('button', {name: 'All'}).click();
    await page.reload();
    assert.equal(await task(first).isChecked(), true);
    assert.equal(await task(second).isChecked(), false);
    assert.deepEqual(failures, []);
    console.log(browser.version());
  } finally {
    await browser.close();
  }
}
const verify = process.argv[3] === 'M2' ? verifySettings : verifyTasks;
verify().catch(error => {
  if (!isolated) console.error(error);
  process.exitCode = 1;
  if (checkingPage && (error instanceof assert.AssertionError || error.name === 'TimeoutError')) {
    process.exitCode = error.message.startsWith('Leaked sort into Blue') ? 3 : 2;
  }
});
