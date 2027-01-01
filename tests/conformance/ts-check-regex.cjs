'use strict';

// The syntax errors of regular expression literals (`checkGrammarRegularExpressionLiteral`).
const lines = (patterns) => patterns.map((p, i) => `const r${i} = ${p};`).join('\n');

const groups = {
  flags: ['/a/g', '/a/gg', '/a/x', '/a/uv', '/a/vu', '/a/dgimsuy', '/a/v', '/a/gimsyudg'],
  unterminated: ['/a', '/(a;', '/[a  ;', '/a{1}) ;', '/x]y'],
  repetition: ['/*a/', '/+/', '/a**/', '/a+?/', '/a??/', '/a{2}{3}/', '/^*/', '/$+/', '/\\b+/', '/(?=a)*/', '/(?!a)+/', '/(?<=a)?/', '/(?<!a){2}/', '/(a)*/', '/|?/'],
  quantifiers: ['/a{,}/', '/a{,1}/', '/a{2,1}/', '/a{1,2}/', '/a{/', '/a{1/', '/a{1,/', '/{/', '/}/', '/a{x}/', '/a{,}/u', '/a{/u', '/a{1/u', '/{/u', '/a{2,1}/u', '/a{99999999999999999999,1}/'],
  brackets: ['/]/', '/)/', '/(/', '/((a)/', '/a)/', '/]/u', '/}/u', '/[/', '/[a/u'],
  groups: ['/(?:a)/', '/(?i:a)/', '/(?-i:a)/', '/(?i-i:a)/', '/(?-:a)/', '/(?g:a)/', '/(?ii:a)/', '/(?x:a)/', '/(?ims-ims:a)/', '/(?a)/', '/(?/', '/(?<a>x)/', '/(?<a>x)(?<a>y)/', '/(?<a>x)|(?<a>y)/', '/((?<a>x)|y)(?<a>z)/', '/(?<1>x)/', '/(?<>x)/', '/(?<a x)/'],
  references: ['/\\k<a>/', '/(?<a>.)\\k<a>/', '/(?<ab>.)\\k<ac>/', '/\\k/', '/\\k/u', '/(?<a>.)\\k/', '/\\1/', '/(.)\\2/', '/(.)(.)\\3/', '/\\1(.)/', '/\\9/u', '/(?<name>.)\\k<nmae>/'],
  escapes: ['/\\c/', '/\\c1/', '/\\cA/', '/\\c/u', '/[\\c]/u', '/\\0/', '/\\00/', '/\\01/', '/[\\1]/', '/\\x1/', '/\\x41/', '/\\u12/', '/\\u0041/', '/\\u{41}/', '/\\u{41}/u', '/\\u{110000}/u', '/\\u{}/u', '/\\u{1/u', '/\\q/', '/\\q/u', '/\\a/u', '/\\-/u', '/[\\-]/u', '/\\/', '/\\8/', '/[\\8]/', '/\\uD834\\uDF06/u', '/\\e/'],
  classes: ['/[a-z]/', '/[z-a]/', '/[\\d-z]/', '/[\\d-z]/u', '/[a-\\d]/u', '/[b-a]/u', '/[--]/', '/[\\b]/', '/[^a]/', '/[\\k]/u', '/[\\B]/u', '/[a-]/', '/[𝘈-𝘡]/', '/[𝘈-𝘡]/u', '/[\\u{1}-\\u{0}]/u'],
  sets: ['/[a&&b]/v', '/[a--b]/v', '/[a&&b--c]/v', '/[a--b&&c]/v', '/[a&&&b]/v', '/[a&b]/v', '/[&&a]/v', '/[--a]/v', '/[a&&]/v', '/[a--]/v', '/[a-z--b]/v', '/[ab--c]/v', '/[a!!]/v', '/[(]/v', '/[{]/v', '/[/]/v', '/[-]/v', '/[|]/v', '/[[a][b]]/v', '/[\\q{abc|d}]/v', '/[^\\q{abc}]/v', '/[^\\q{a|b}]/v', '/\\q{a}/v', '/[\\q]/v', '/[a-\\q{x}]/v', '/[\\p{RGI_Emoji}]/v', '/[^\\p{RGI_Emoji}]/v', '/[z-a]/v', '/[^[\\q{ab}]]/v', '/[\\&\\!\\#]/v', '/[a&&[b]]/v', '/[[a]-z]/v', '/[a-[z]]/v'],
  properties: ['/\\p{L}/u', '/\\p{Letter}/u', '/\\p{Lettr}/u', '/\\p{General_Category=L}/u', '/\\p{gc=Lx}/u', '/\\p{Scrpt=Latin}/u', '/\\p{Script=Latn}/u', '/\\p{Script=Latni}/u', '/\\p{=L}/u', '/\\p{Script=}/u', '/\\p{}/u', '/\\p{L}/', '/\\p/u', '/\\p/', '/\\P{ASCII}/u', '/\\p{RGI_Emoji}/u', '/\\p{RGI_Emoji}/v', '/\\P{RGI_Emoji}/v', '/\\p{L/u', '/[\\p{Nd}]/u', '/\\p{Alphabetc}/u'],
  modern: ['/(?<a>x)/', '/a/s', '/a/d', '/a/v', '/a/y', '/a/u', '/(?s:a)/'],
  mixed: ['/(?<=)(?<!)(?=)(?!)/', '/a|b|c/', '/.../g', '/^(\\d{4})-(\\d{2})$/', '/[\\w.+-]+@[\\w-]+\\.[\\w.]+/i', '/\\/\\*[\\s\\S]*?\\*\\//g', '/(?:)/'],
};

module.exports = () => {
  const cases = [];
  for (const [name, patterns] of Object.entries(groups)) {
    const source = lines(patterns);
    cases.push({ name: `regex-${name}`, files: [['file:///main.ts', source]], options: {} });
    cases.push({ name: `regex-${name}-es5`, files: [['file:///main.ts', source]], options: { target: 1 } });
    cases.push({ name: `regex-${name}-es2018`, files: [['file:///main.js', source]], options: { target: 5, checkJs: true, allowJs: true } });
  }
  // One file with each alone, so that one error does not hide another.
  const all = Object.values(groups).flat();
  all.forEach((pattern, i) => cases.push({ name: `regex-one-${i}`, files: [['file:///main.ts', `const r = ${pattern};`]], options: { target: 99 } }));
  return cases;
};
