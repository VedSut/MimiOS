// Собирает apps/mimi/assets/emoji/emoji.txt: порядок и состав из Unicode emoji-test, русские и английские слова из CLDR.
// Запуск: node tools/emoji.mjs <папка>, в папке emoji-test.txt и annotations[Derived]-{ru,en}.json (cldr-json).
// Строка: эмодзи, он же со светлой кожей (или пусто), название, слова по-русски, слова по-английски — через табуляцию.
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

const dir = process.argv[2];
const load = (l) => {
  const read = (n) => JSON.parse(fs.readFileSync(path.join(dir, `${n}-${l}.json`), 'utf8'))[n].annotations;
  return { ...read('annotationsDerived'), ...read('annotations') };
};
const ru = load('ru'), en = load('en');
const GROUPS = {
  'Smileys & Emotion': 'Смайлы', 'People & Body': 'Люди и жесты', 'Animals & Nature': 'Животные и природа', 'Food & Drink': 'Еда и напитки',
  'Travel & Places': 'Поездки и места', 'Activities': 'Праздники и спорт', 'Objects': 'Вещи', 'Symbols': 'Символы и флаги', 'Flags': 'Символы и флаги',
};
const TONE = /[\u{1F3FB}-\u{1F3FF}]/gu;
const bare = (s) => s.replace(/\uFE0F/g, '');
const list = [], toned = new Map();
let group = '', sub = '';
for (const line of fs.readFileSync(path.join(dir, 'emoji-test.txt'), 'utf8').split('\n')) {
  let m;
  if ((m = line.match(/^# group: (.+)/))) group = m[1].trim();
  else if ((m = line.match(/^# subgroup: (.+)/))) sub = m[1].trim();
  else if ((m = line.match(/^([0-9A-F ]+?)\s*; fully-qualified\s*# \S+ E[\d.]+ (.+)/))) {
    // флагов стран в шрифте Windows нет: вместо них видны две буквы
    if (!GROUPS[group] || sub === 'country-flag' || sub === 'subdivision-flag') continue;
    const e = String.fromCodePoint(...m[1].split(' ').map((h) => parseInt(h, 16)));
    const tones = e.match(TONE);
    if (tones) {
      if (tones.every((t) => t === '\u{1F3FB}')) { const k = bare(e.replace(TONE, '')); if (!toned.has(k) || toned.get(k).length > e.length) toned.set(k, e); }
      continue;
    }
    list.push({ g: GROUPS[group], e, name: m[2].trim() });
  }
}
const words = (a, skip) => [...new Set((a ?? []).join(' ').toLowerCase().replace(/ё/g, 'е').split(/[^\p{L}\p{N}#*+-]+/u))].filter((w) => w && !skip.has(w)).join(' ');
const out = ['# Unicode Emoji 15.1 и CLDR, © Unicode, Inc., лицензия рядом. Файл собран tools/emoji.mjs, руками не править.'];
let cur = '';
for (const { g, e, name } of list) {
  if (g !== cur) { out.push('@' + g); cur = g; }
  const r = ru[bare(e)] ?? ru[e], n = en[bare(e)] ?? en[e];
  const title = (r?.tts?.[0] ?? name).replace(/:\s*,\s*/, ', ');
  const own = new Set(title.toLowerCase().replace(/ё/g, 'е').split(/[^\p{L}\p{N}]+/u));
  out.push([e, toned.get(bare(e)) ?? '', title, words(r?.default, own), words([name, ...(n?.default ?? [])], new Set())].join('\t'));
}
fs.writeFileSync(fileURLToPath(new URL('../apps/mimi/assets/emoji/emoji.txt', import.meta.url)), out.join('\n') + '\n');
console.log(list.length, 'эмодзи, с цветом кожи', list.filter((x) => toned.has(bare(x.e))).length, ', без русского названия', list.filter((x) => !(ru[bare(x.e)] ?? ru[x.e])).map((x) => x.e + x.name).join(', '));
