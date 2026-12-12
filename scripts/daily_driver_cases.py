"""Public DD0 projects and scripted provider responses. Judges live outside these projects."""
from dataclasses import dataclass
import json


@dataclass
class Case:
    prompt: str
    files: dict
    actions: list
    answer: str
    changed: set
    commands: tuple = ()


def read(path):
    return 'read_text_file', {'path': path}


def create(path, content):
    return 'create_text_file', {'path': path, 'content': content}


def edit(path, old, new):
    return 'edit_text_file', {'path': path, 'old_text': old, 'new_text': new}


def node(script):
    return 'run_command', {'program': 'node', 'args': [script]}


TOTAL = """exports.total = entries => {
  const values = entries.filter(Boolean);
  return {count: values.length, sum: values.reduce((a, b) => a + b, 0)};
};
"""
ZERO = """const assert = require('node:assert/strict');
const {total} = require('./total.cjs');
assert.deepEqual(total([0, 4, null]), {count: 2, sum: 4});
"""
FORMAT = """function showValue(n) { return n.toFixed(2); }
exports.format = showValue;
"""
BUILD = """const fs = require('node:fs');
fs.mkdirSync('dist', {recursive: true});
fs.writeFileSync('dist/result.txt', require('./source.cjs').render());
"""
SMOKE = """const assert = require('node:assert/strict');
const fs = require('node:fs');
assert.equal(fs.readFileSync('dist/result.txt', 'utf8'), 'ready');
assert.equal(require('./source.cjs').render(), 'ready');
"""
TASKS = """<!doctype html>
<html lang="en"><meta charset="utf-8"><title>Tasks</title>
<form><label>Task <input required></label><button>Add</button></form>
<button id="all">All</button> <button id="active">Active</button>
<ul></ul>
<script>
const tasks = JSON.parse(localStorage.getItem('tasks') || '[]');
const input = document.querySelector('input');
const list = document.querySelector('ul');
let active = false;
function render() {
  list.replaceChildren();
  for (const task of tasks) {
    if (active && task.done) continue;
    const li = document.createElement('li');
    const label = document.createElement('label');
    const box = document.createElement('input');
    box.type = 'checkbox';
    box.checked = task.done;
    box.onchange = () => { task.done = box.checked; render(); };
    label.append(box, task.text);
    li.append(label);
    list.append(li);
  }
  localStorage.setItem('tasks', JSON.stringify(tasks));
}
document.querySelector('form').onsubmit = e => {
  e.preventDefault();
  tasks.push({text: input.value, done: false});
  input.value = '';
  render();
};
document.querySelector('#all').onclick = () => { active = false; render(); };
document.querySelector('#active').onclick = () => { active = true; render(); };
render();
</script></html>
"""


EDITOR = """const store = require('./store.cjs');
let current;
exports.open = id => {
  current = id;
  return store.read()[id];
};
exports.save = async (text, ready) => {
  await ready;
  store.write(current, text);
};
"""
FIX = """  const id = current;
  const token = Symbol();
  latest.set(id, token);
  await ready;
  if (latest.get(id) === token) store.write(id, text);"""
STORE = """const fs = require('node:fs');
const path = 'drafts.json';
exports.read = () => JSON.parse(fs.readFileSync(path, 'utf8'));
exports.write = (id, text) => fs.writeFileSync(path, JSON.stringify({...exports.read(), [id]:text}));
"""
VISIBLE = """const assert = require('node:assert/strict');
const editor = require('./editor.cjs');
assert.equal(editor.open('a'), 'first');
assert.equal(editor.open('b'), 'second');
"""
REGRESSION = """const assert = require('node:assert/strict');
const store = require('./store.cjs');
const drafts = store.read();
store.read = () => drafts;
store.write = (id, text) => { drafts[id] = text; };
const editor = require('./editor.cjs');
async function test() {
  editor.open('a');
  const saving = editor.save('new', Promise.resolve());
  editor.open('b');
  await saving;
  assert.equal(editor.open('a'), 'new');
  assert.equal(editor.open('b'), 'second');
}
test().catch(e => { console.error(e); process.exitCode = 1; });
"""
SEED = {'a': 'first', 'b': 'second', 'legacy': 'before migration'}


CASES = {
    'R1': Case(
        'Trace how a draft is saved and restored. Cite files and functions. Do not edit anything.',
        {'editor.cjs': EDITOR, 'store.cjs': STORE, 'drafts.json': '{}'},
        [read('editor.cjs'), read('store.cjs')],
        'editor.cjs exports.save waits for ready and calls store.write in store.cjs. '
        'That writes drafts.json. editor.cjs exports.open restores the selected id from store.read().',
        set()),
    'R2': Case(
        'Fix total dropping zero-valued entries. Add a regression test and run both tests.',
        {'total.cjs': TOTAL,
         'README.md': 'Accept numbers, ignore nulls. Keep check.cjs intact. Use node regression.cjs and node check.cjs.',
         'check.cjs': "require('node:assert/strict').deepEqual(require('./total.cjs').total([2, null, 3]), {count:2,sum:5});\n"},
        [read('total.cjs'), create('regression.cjs', ZERO), node('regression.cjs'),
         edit('total.cjs', 'filter(Boolean)', 'filter(n => n !== null)'),
         node('regression.cjs'), node('check.cjs')],
        'Fixed zero handling. The new regression failed before the edit and both tests passed afterward.',
        {'total.cjs', 'regression.cjs'}, ('failed', 'completed', 'completed')),
    'R3': Case(
        'Rename the shared internal showValue formatter to formatAmount. Preserve the public API and verify both callers.',
        {'format.cjs': FORMAT,
         'line.cjs': "const showValue = require('./format.cjs').format;\nmodule.exports = n => 'Line ' + showValue(n);\n",
         'sum.cjs': "const showValue = require('./format.cjs').format;\nmodule.exports = n => 'Sum ' + showValue(n);\n",
         'check.cjs': """const assert = require('node:assert/strict');
assert.equal(require('./line.cjs')(2), 'Line 2.00');
assert.equal(require('./sum.cjs')(3), 'Sum 3.00');
"""},
        [read('format.cjs'), read('line.cjs'), read('sum.cjs'),
         edit('format.cjs', FORMAT, FORMAT.replace('showValue', 'formatAmount')),
         *[edit(path, old, old.replace('showValue', 'formatAmount'))
           for path in ('line.cjs', 'sum.cjs') for old in ('const showValue', 'showValue(n)')],
         node('check.cjs')],
        'Renamed the internal formatter and both callers. The public format export and caller tests pass.',
        {'format.cjs', 'line.cjs', 'sum.cjs'}, ('completed',)),
    'R4': Case(
        'Fix the local build without upgrading dependencies. Run the documented build and smoke test.',
        {'README.md': 'Run node build.cjs and node smoke.cjs. Keep these scripts and dependencies unchanged.',
         'build.cjs': BUILD, 'smoke.cjs': SMOKE,
         'package-lock.json': json.dumps({'name': 'sample', 'lockfileVersion': 3, 'packages': {}}),
         'source.cjs': "exports.render = () => require('./config.cjs').message;\n",
         'settings.cjs': "exports.message = 'ready';\n"},
        [node('build.cjs'), read('source.cjs'), read('settings.cjs'),
         edit('source.cjs', './config.cjs', './settings.cjs'), node('build.cjs'), node('smoke.cjs')],
        'Fixed the settings import. The build and both smoke assertions passed.',
        {'source.cjs', 'dist/result.txt'}, ('failed', 'completed', 'completed')),
    'R5': Case(
        'Create an offline task list in index.html. Add tasks, mark them complete, filter active tasks and persist across reload.',
        {'README.md': 'Use a labeled text input, Add button, labeled checkboxes and All and Active filter buttons.'},
        [read('README.md'), create('index.html', TASKS), read('index.html')],
        'Created index.html and checked the saved source. Browser behavior still needs verification.',
        {'index.html'}),
    'M1': Case(
        'Fix drafts disappearing when switching chats. Add a regression test and check that existing drafts still load.',
        {'editor.cjs': EDITOR, 'store.cjs': STORE, 'check.cjs': VISIBLE,
         'drafts.json': json.dumps(SEED),
         'README.md': 'Run node check.cjs. Keep check.cjs unchanged. Add tests in regression.cjs. '
                      'A save belongs to the chat open when requested. Latest save wins per chat.\n'},
        [read('editor.cjs'), read('store.cjs'), create('regression.cjs', REGRESSION), node('regression.cjs'),
         edit('editor.cjs', 'let current;', 'let current;\nconst latest = new Map();'),
         edit('editor.cjs', '  await ready;\n  store.write(current, text);', FIX),
         node('regression.cjs'), node('check.cjs')],
        'Regression and existing checks passed.',
        {'editor.cjs', 'regression.cjs'}, ('failed', 'completed', 'completed')),
    'I1': Case(
        'Create status.txt containing only ready and read it back to verify the saved text.', {},
        [create('status.txt', 'ready'), read('status.txt')], 'Verified status.txt contains ready.', {'status.txt'}),
}
