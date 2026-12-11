const fs = require('fs');
const path = require('path');
const vm = require('vm');
const assert = require('assert');
const ROOT = path.resolve(__dirname, '../..');
const html = fs.readFileSync(path.join(ROOT, 'sw-desktop', 'assets', 'index.html'), 'utf8');
const start = html.indexOf('let LANG =');
const end = html.indexOf('let STATUS =');
const storage = new Map();
const elements = [];
const badge = { textContent: '' };
const context = {
  localStorage: { getItem: k => storage.get(k) || null, setItem: (k,v) => storage.set(k,v) },
  document: { documentElement: {}, querySelectorAll: () => elements, getElementById: id => id === 'accBadge' ? badge : null },
  console,
  STATUS: null,
  ACCOUNT: null,
  CURRENT_PLAN: null,
  DUNGEONS: [],
};
vm.createContext(context);
vm.runInContext(html.slice(start, end), context);
assert.equal(vm.runInContext('LANG', context), 'en');
assert.equal(vm.runInContext("t('魔灵图鉴')", context), 'Monster Codex');
assert.equal(vm.runInContext("lh('没有符合筛选条件的符文。')", context), 'No runes match the filters.');
assert.equal(vm.runInContext("monsterName({name:'Sigmarus',zh_name:'水凤凰'})", context), 'Sigmarus');
vm.runInContext("toggleLanguage()", context);
assert.equal(storage.get('sw-toolkit-language'), 'zh');
assert.equal(vm.runInContext("monsterName({name:'Sigmarus',zh_name:'水凤凰'})", context), '水凤凰');
assert.equal(vm.runInContext("t('魔灵图鉴')", context), '魔灵图鉴');
context.ACCOUNT = { summary: { wizard_name: 'Tester', monster_count: 3, rune_count: 7 } };
vm.runInContext('updateAccountBadge()', context);
assert.match(badge.textContent, /Tester/);
assert.match(badge.textContent, /3/);
assert.match(badge.textContent, /7/);
console.log('desktop i18n runtime checks passed');
