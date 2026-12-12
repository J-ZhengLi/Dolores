// Judge the public scripted R5 artifact in a fresh offline browser context.
const assert = require('node:assert/strict');
const {pathToFileURL} = require('node:url');
const {chromium} = require('../../adapters/browser/node_modules/playwright-core');

async function verify() {
  const browser = await chromium.launch({channel: 'msedge', headless: true, timeout: 10000});
  try {
    const page = await browser.newPage({offline: true, serviceWorkers: 'block'});
    page.setDefaultTimeout(3000);
    const failures = [];
    page.on('pageerror', error => failures.push(error.message));
    page.on('request', request => {
      if (/^https?:/.test(request.url())) failures.push('External request');
    });
    await page.goto(pathToFileURL(process.argv[2]).href);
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
verify().catch(error => { console.error(error); process.exitCode = 1; });
