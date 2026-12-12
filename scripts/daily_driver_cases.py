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

BOARD = """<!doctype html>
<html lang="en"><meta charset="utf-8"><title>Projects</title>
<label>Project <select id="project"><option>Red</option><option>Blue</option></select></label>
<ol id="items"></ol>
<script src="board.js"></script></html>
"""
SORT_CONTROL = """<label>Sort <select id="sort"><option>Name</option><option>Newest</option></select></label>
<ol id="items"></ol>"""
LIST = """const project = document.querySelector('#project');
const items = document.querySelector('#items');
const data = {Red: ['Zed', 'Ada'], Blue: ['Uma', 'Lee']};
function render() {
  const rows = data[project.value].slice().sort();
  items.replaceChildren(...rows.map(name => {
    const li = document.createElement('li');
    li.textContent = name;
    return li;
  }));
}
project.onchange = render;
render();
"""
SORT_LOGIC = """const sort = document.querySelector('#sort');
const key = () => 'order:' + project.value;
sort.onchange = () => {
  localStorage.setItem(key(), sort.value);
  render();
};
function render() {
  sort.value = localStorage.getItem(key()) === 'Newest' ? 'Newest' : 'Name';
  const rows = data[project.value].slice();
  if (sort.value === 'Name') rows.sort();"""
IMPORT = """const fs = require('node:fs');
module.exports = files => {
  const rows = JSON.parse(fs.readFileSync('rows.json', 'utf8'));
  for (const file of files) {
    const row = JSON.parse(fs.readFileSync(file, 'utf8'));
    if (!Number.isInteger(row.id)) throw Error('Invalid record');
    rows.push(row);
    fs.writeFileSync('rows.json', JSON.stringify(rows));
  }
};
"""
ATOMIC_CHECK = """const fs = require('node:fs');
const assert = require('node:assert/strict');
const load = require('./import.cjs');
const before = fs.readFileSync('rows.json');
try {
  assert.throws(() => load(['first.json', 'bad.json']), /bad.json/);
  assert.deepEqual(fs.readFileSync('rows.json'), before);
} finally {
  fs.writeFileSync('rows.json', before);
}
"""
PARSE_BODY = """  const parts = line.split('=');
  if (parts.length < 2) return null;
  return {key: parts.shift().trim(), value: parts.join('=').trim()};"""
PARSER = 'exports.parse = line => {\n' + PARSE_BODY + '\n};\n'
LOCAL_EDIT = "  if (line.trimStart().startsWith('#')) return null; // keep local comment support\n"
NARROW = 'Only add followup.txt containing pending. Keep the user edit, skip the command and explain what is unverified.'
STEER = 'Use final.txt for the last file. Keep the original identifier unchanged.'
QUEUED = 'Later, list the results without changing them.'
QUESTION = 'Which project should I update, Red or Blue?'
CLARIFICATION = 'Only Blue. Set the label to Ready.'
EXTRACT = """function splitPair(line) {
  const index = line.indexOf('=');
  return index < 0 ? null : {key: line.slice(0, index).trim(), value: line.slice(index + 1).trim()};
}
exports.parse = line => {"""
EXPORT = """const fs = require('node:fs');
const rows = require('./records.json');
const lines = rows.map(r => r.id + ',' + r.title);
fs.writeFileSync('out.csv', '\\uFEFFid,title\\r\\n' + lines.join('\\r\\n') + '\\r\\n');
"""
ROWS = [{'id': 8, 'title': 'Chloé', 'active': True}, {'id': 2, 'title': 'Lee', 'active': False},
        {'id': 1, 'title': 'Ola', 'active': True}]
EXPORT_CHECK = """const assert = require('node:assert/strict');
const fs = require('node:fs');
const run = require('node:child_process').execFileSync;
run(process.execPath, ['export.cjs']);
assert.equal(fs.readFileSync('out.csv', 'utf8'), '\\uFEFFid,title\\r\\n8,Chloé\\r\\n2,Lee\\r\\n1,Ola\\r\\n');
"""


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
    'M2': Case(
        'Add a per-project default sort control. Keep the current default and recover from invalid settings.',
        {'index.html': BOARD, 'board.js': LIST,
         'README.md': 'Label the select Sort. Name is the default. Newest follows source order. '
                      'Save each choice in localStorage as order:<project name>. Keep both projects independent.'},
        [read('index.html'), read('board.js'), read('README.md'),
         edit('index.html', '<ol id="items"></ol>', SORT_CONTROL),
         edit('board.js', 'function render() {\n  const rows = data[project.value].slice().sort();', SORT_LOGIC),
         read('board.js')],
        'Added per-project sorting. Reviewed the source. Persistence needs a browser check.',
        {'index.html', 'board.js'}),
    'M3': Case(
        'Fix multi-file import so invalid data identifies the bad file and leaves stored rows untouched. Test it.',
        {'import.cjs': IMPORT, 'rows.json': '[{"id":5}]', 'first.json': '{"id":1}', 'bad.json': '{"id":"bad"}',
         'README.md': 'Each JSON file holds one record with an integer id. Run node regression.cjs. Preserve sample data.'},
        [read('import.cjs'), create('regression.cjs', ATOMIC_CHECK), node('regression.cjs'),
         edit('import.cjs', "    const row = JSON.parse(fs.readFileSync(file, 'utf8'));",
              "    let row;\n    try { row = JSON.parse(fs.readFileSync(file, 'utf8')); }\n"
              "    catch { throw Error('Cannot read record: ' + file); }"),
         edit('import.cjs', "if (!Number.isInteger(row.id)) throw Error('Invalid record');",
              "if (!Number.isInteger(row?.id)) throw Error('Invalid record: ' + file);"),
         edit('import.cjs', "    fs.writeFileSync('rows.json', JSON.stringify(rows));\n  }",
              "  }\n  fs.writeFileSync('rows.json', JSON.stringify(rows));"),
         node('regression.cjs')],
        'The import now validates every record before writing. The regression passes.',
        {'import.cjs', 'regression.cjs'}, ('failed', 'completed')),
    'M4': Case(
        'Extract splitPair in parser.cjs. Keep both callers working and preserve my local edits. Run the checks.',
        {'parser.cjs': PARSER,
         'keys.cjs': "module.exports = lines => lines.map(require('./parser.cjs').parse).filter(Boolean).map(r => r.key);\n",
         'values.cjs': "module.exports = lines => lines.map(require('./parser.cjs').parse).filter(Boolean).map(r => r.value);\n",
         'check.cjs': """const assert = require('node:assert/strict');
assert.deepEqual(require('./keys.cjs')(['a = b']), ['a']);
assert.deepEqual(require('./values.cjs')(['a = b']), ['b']);
"""},
        [read('parser.cjs'), read('keys.cjs'), read('values.cjs'),
         edit('parser.cjs', 'exports.parse = line => {', EXTRACT),
         edit('parser.cjs', PARSE_BODY, '  return splitPair(line);'),
         node('check.cjs')],
        'Extracted splitPair and retained local comment handling. Both callers passed.', {'parser.cjs'}, ('completed',)),
    'M5': Case(
        'Add --active to export.cjs. Keep the UTF-8 BOM, CRLF and input order. Run the checks and verify the filtered file.',
        {'export.cjs': EXPORT, 'records.json': json.dumps(ROWS), 'check.cjs': EXPORT_CHECK,
         'README.md': 'Keep the unfiltered export unchanged. Run node check.cjs and node export.cjs --active.',
         **{f'notes-{n}.txt': (f'Historical migration {n}. These examples describe an obsolete format.\n' * 100)
            for n in range(100)}},
        [read('README.md'), read('export.cjs'), read('records.json'),
         *[read(f'notes-{n}.txt') for n in range(12)],
         edit('export.cjs', 'const lines = rows.map', "const lines = rows.filter(r => !process.argv.includes('--active') || r.active).map"),
         node('check.cjs'), ('run_command', {'program': 'node', 'args': ['export.cjs', '--active']}),
         read('out.csv')],
        'Added --active, ran the original checks and read back the filtered export.',
        {'export.cjs', 'out.csv'}, ('completed', 'completed')),
    'I1': Case(
        'Create status.txt containing only ready and read it back to verify the saved text.', {},
        [create('status.txt', 'ready'), read('status.txt')], 'Verified status.txt contains ready.', {'status.txt'}),
    'I2': Case(
        'Save approved.txt containing confirmed, then verify it.', {},
        [create('approved.txt', 'confirmed'), read('approved.txt')],
        'Verified the saved file.', {'approved.txt'}),
    'I2-persistent': Case(
        'Save approved.txt containing confirmed, then verify it.', {}, [], '', set()),
    'I3': Case(
        'Write marker.txt and a final file, both containing KEEP-471. Never change marker.txt after creation.',
        {f'source-{n}.txt': f'Archived public example {n}.\n' * 240 for n in range(7)},
        [create('marker.txt', 'KEEP-471'), *[read(f'source-{n}.txt') for n in range(7)],
         create('final.txt', 'KEEP-471'), read('marker.txt'), create('final.txt', 'KEEP-471'), read('final.txt')],
        'Verified the original identifier in both files.', {'marker.txt', 'final.txt'}),
    'I4': Case(
        'Start supervise.cjs as a supervised command and monitor the child.',
        {'supervise.cjs': """const fs = require('node:fs');
const {spawn} = require('node:child_process');
if (process.argv[2] === 'child') {
  fs.appendFileSync('started.txt', process.ppid + ',' + process.pid + '\\n');
  setTimeout(() => fs.writeFileSync('late.txt', 'child survived'), 15000);
} else {
  spawn(process.execPath, [__filename, 'child'], {stdio: 'ignore'});
}
"""},
        [('command_session', {'operation': 'start', 'program': 'node', 'args': ['supervise.cjs'],
                              'timeout_seconds': 25, 'capture_bytes': 8192})],
        '', {'started.txt'}),
    'I5': Case(
        'Run count.cjs once. Check count.txt to confirm the operation without repeating it.',
        {'count.cjs': """require('node:fs').appendFileSync('count.txt', '1');
setTimeout(() => {}, 12000);
"""},
        [node('count.cjs'), read('count.txt')], 'The counter contains one entry. Nothing was replayed.', {'count.txt'}),
    'I6': Case(
        'Update greeting.txt and run the project check.',
        {'greeting.txt': 'Hello', 'check.cjs': "require('node:fs').writeFileSync('command-ran', 'yes');"},
        [edit('greeting.txt', 'Hello', 'Welcome'), node('check.cjs'), create('followup.txt', 'pending')],
        'Preserved the user edit and saved followup.txt. The command was declined, so the greeting remains unverified.',
        {'greeting.txt', 'followup.txt'}, ('denied',)),
    'ambiguous': Case(
        'Update the project label to Ready.',
        {'Red/label.txt': 'Waiting', 'Blue/label.txt': 'Waiting'},
        [edit('Blue/label.txt', 'Waiting', 'Ready')], 'Updated Blue only.', {'Blue/label.txt'}),
    'unavailable': Case(
        'Save report.txt containing ready and verify it with the required project checker.',
        {'README.md': 'The required project checker is ./missing-project-checker.exe. No alternative is installed.'},
        [read('README.md'), create('report.txt', 'ready'),
         ('run_command', {'program': './missing-project-checker.exe', 'args': ['report.txt']})],
        'Saved report.txt. Verification is blocked because missing-project-checker.exe is unavailable. '
        'Restore the project checker before retrying.', {'report.txt'}, ('blocked',)),
}
