// Random lines broken by Monaco's monospace line breaks computer and by
// Ferroedit's port of it, including breaking again after the wrapping
// column changes, and then the positions of model and view lines in
// each other, against Monaco's line projections.
//
//   node tests/conformance/linebreaks-run.cjs   (needs target/pkg-node)
const path = require('node:path');
const { pathToFileURL } = require('node:url');

const ROOT = path.resolve(__dirname, '../..');
const wasm = require(path.join(ROOT, 'target/pkg-node/ferroedit_wasm.js'));
const MONACO = path.join(ROOT, 'node_modules/monaco-editor/esm/vs/editor/common');

const BEFORE = '([{‘“〈《「『【〔（［｛｢£¥＄￡￥+＋';
const AFTER = ' \t})]?|/&.,;¢°′″‰℃、。｡､￠，．：；？！％・･ゝゞヽヾーァィゥェォッャュョヮヵヶぁぃぅぇぉっゃゅょゎゕゖㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿ々〻ｧｨｩｪｫｬｭｮｯｰ”〉》」』】〕）］｝｣';

const PIECES = ['a', 'b', 'word', 'longidentifiername', ' ', ' ', ' ', '  ', '\t', '.', ',', ';', '(', ')', '[',
  ']', '{', '}', '/', '-', '+', '"', '\\', 'n', '\\n', '?', '|', '&', '中', '文', 'ア', 'ー', '。', '（', '）',
  '한', '𝕏', '😀', '\u0001', '\u00e9', '\u3000', '$', '£', '‘', '”', '°'];

let seed = 7;
const random = (n) => {
  seed = (seed * 1103515245 + 12345) % 2147483648;
  return Math.floor(seed / 65536) % n;
};
const pick = (list) => list[random(list.length)];

function line() {
  let text = random(3) === 0 ? pick(['  ', '    ', '\t', '\t\t', ' \t', '                  ']) : '';
  const count = 1 + random(40);
  // Some lines draw from few pieces, so there are long runs with no break.
  const pieces = random(4) === 0 ? [pick(PIECES), pick(PIECES)] : PIECES;
  for (let i = 0; i < count; i++) text += pick(pieces);
  return text;
}

async function main() {
  const { MonospaceLineBreaksComputerFactory } = await import(
    pathToFileURL(path.join(MONACO, 'viewModel/monospaceLineBreaksComputer.js')));
  const factory = new MonospaceLineBreaksComputerFactory(BEFORE, AFTER);
  const flat = (data) => data
    ? [data.wrappedTextIndentLength, ...data.breakOffsets.flatMap((o, i) => [o, data.breakOffsetsVisibleColumn[i]])]
    : null;
  let compared = 0;
  let wrapped = 0;
  const failures = [];
  for (let run = 0; run < 4000; run++) {
    const halfwidth = pick([1, 8.4, 7.7]);
    const fullwidth = pick([2 * halfwidth, 14, 13.2]);
    const settings = {
      tabSize: pick([1, 2, 4, 4, 8]),
      indent: pick([0, 1, 1, 2, 3]),
      wordBreak: pick(['normal', 'normal', 'keepAll']),
      escaped: random(6) === 0,
    };
    const fontInfo = { typicalHalfwidthCharacterWidth: halfwidth, typicalFullwidthCharacterWidth: fullwidth, fontSize: 14 };
    const texts = Array.from({ length: 8 }, line);
    const column = () => pick([1, 2, 3, 5, 8, 10, 13, 20, 27, 40, 60, 80]);
    const monaco = (col, previous) => {
      const computer = factory.createLineBreaksComputer(
        { getLineContent: (i) => texts[i - 1], getLineInjectedText: () => null },
        fontInfo, settings.tabSize, col, settings.indent, settings.wordBreak, settings.escaped, false);
      texts.forEach((_, i) => computer.addRequest(i + 1, previous ? previous[i] : null));
      return computer.finalize();
    };
    const ferroedit = (col) => new wasm.LineBreaker(col, settings.tabSize, halfwidth, fullwidth, 14,
      ['none', 'same', 'indent', 'deepIndent'][settings.indent], settings.wordBreak, settings.escaped, BEFORE, AFTER);

    let col = column();
    let theirs = monaco(col);
    let breaker = ferroedit(col);
    let ours = texts.map((text) => breaker.compute(text));
    const check = (label) => {
      texts.forEach((text, i) => {
        compared++;
        const a = JSON.stringify(flat(theirs[i]));
        const b = JSON.stringify(ours[i] ? Array.from(ours[i]) : null);
        if (a !== 'null') wrapped++;
        if (a !== b && failures.length < 5) failures.push({ label, run, col, ...settings, halfwidth, fullwidth, text, monaco: a, ferroedit: b });
        if (a !== b) failures.count = (failures.count || 0) + 1;
      });
    };
    check('fresh');
    // Change the column a few times, breaking each line from its last breaks.
    for (let step = 0; step < 3; step++) {
      col = column();
      breaker = ferroedit(col);
      const next = monaco(col, theirs);
      ours = texts.map((text, i) => {
        const reuses = ours[i] && !(settings.escaped && text.includes('"') && text.includes('\\n'));
        return reuses ? breaker.recompute(text, ours[i]) : breaker.compute(text);
      });
      theirs = next;
      check('again');
    }
  }
  // Positions: documents of random lines with some folded away.
  const { createModelLineProjection } = await import(
    pathToFileURL(path.join(MONACO, 'viewModel/modelLineProjection.js')));
  for (let run = 0; run < 400; run++) {
    const texts = Array.from({ length: 1 + random(12) }, line);
    const model = {
      getLineContent: (i) => texts[i - 1],
      getLineLength: (i) => texts[i - 1].length,
      getLineMaxColumn: (i) => texts[i - 1].length + 1,
      getLineMinColumn: () => 1,
    };
    const col = pick([-1, 3, 8, 13, 27, 40]);
    const tabSize = pick([2, 4]);
    const indent = pick([0, 1, 2, 3]);
    const computer = factory.createLineBreaksComputer(
      { getLineContent: model.getLineContent, getLineInjectedText: () => null },
      { typicalHalfwidthCharacterWidth: 8, typicalFullwidthCharacterWidth: 16, fontSize: 14 },
      tabSize, col, indent, 'normal', false, false);
    texts.forEach((_, i) => computer.addRequest(i + 1, null));
    const data = computer.finalize();
    // Folded ranges never hide the first line.
    const hidden = [];
    for (let l = 2; l <= texts.length; l++) {
      if (random(5) === 0) {
        const end = Math.min(texts.length, l + random(3));
        hidden.push(l, end);
        l = end + 1;
      }
    }
    const visible = texts.map((_, i) => !hidden.some((h, k) => k % 2 === 0 && h <= i + 1 && i + 1 <= hidden[k + 1]));
    const projections = data.map((d, i) => createModelLineProjection(d, visible[i]));
    const editor = new wasm.FerroeditEditor(texts.join('\n'), undefined);
    editor.setWrapping(col, tabSize, 8, 16, 14, ['none', 'same', 'indent', 'deepIndent'][indent], 'normal', false, BEFORE, AFTER);
    editor.setHiddenAreas(new Uint32Array(hidden));
    const expect = (label, a, b) => {
      compared++;
      if (JSON.stringify(a) !== JSON.stringify(b)) {
        failures.count = (failures.count || 0) + 1;
        if (failures.length < 5) failures.push({ label, run, col, tabSize, indent, texts, hidden, monaco: a, ferroedit: b });
      }
    };
    let viewLine = 0;
    const viewLines = [];
    projections.forEach((projection, i) => {
      const l = i + 1;
      expect(`before ${l}`, viewLine, editor.viewLinesBefore(l));
      const count = projection.getViewLineCount();
      if (count) {
        for (let column = 1; column <= texts[i].length + 1; column++) {
          const p = projection.getViewPositionOfModelPosition(viewLine + 1, column);
          expect(`view ${l},${column}`, [p.lineNumber, p.column], Array.from(editor.viewPosition(l, column)));
        }
      }
      for (let index = 0; index < count; index++) viewLines.push([projection, l, index]);
      viewLine += count;
    });
    expect('count', viewLine, editor.viewLineCount());
    viewLines.forEach(([projection, l, index], i) => {
      const min = projection.getViewLineMinColumn(model, l, index);
      const max = projection.getViewLineMaxColumn(model, l, index);
      for (let column = min; column <= max; column++) {
        expect(`model ${i + 1},${column}`, [l, projection.getModelColumnOfViewPosition(index, column)],
          Array.from(editor.modelPosition(i + 1, column)));
      }
    });
    editor.free();
  }

  const failed = failures.count || 0;
  for (const failure of failures) console.log(JSON.stringify(failure));
  console.log(`${failed ? 'FAIL' : 'ok'} wrapping: ${compared - failed} of ${compared} lines and positions match (${wrapped} lines wrapped)`);
  process.exitCode = failed ? 1 : 0;
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
