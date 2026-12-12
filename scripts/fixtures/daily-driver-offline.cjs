// Judge only the public scripted fixtures in disposable offline browser contexts.
const assert = require('node:assert/strict');
const {pathToFileURL} = require('node:url');
const {chromium} = require('../../adapters/browser/node_modules/playwright-core');

async function verifySettings() {
  const profile = process.argv[4];
  for (const restart of [false, true]) {
    const context = await chromium.launchPersistentContext(profile, {
      channel: 'msedge', headless: true, timeout: 10000, offline: true, serviceWorkers: 'block',
    });
    try {
      const page = context.pages()[0];
      page.setDefaultTimeout(3000);
      const errors = [];
      page.on('pageerror', error => errors.push(error.message));
      await page.goto(pathToFileURL(process.argv[2]).href);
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
const verify = process.argv[3] === 'M2' ? verifySettings : verifyTasks;
verify().catch(error => { console.error(error); process.exitCode = 1; });
