// Conformance of the Rust port of TypeScript's checker (crates/ferroedit-ts-checker) with the pinned
// typescriptServices.js that Monaco's TypeScript worker runs: the same files and options are given
// to a language service that hosts them as the worker does, and to the port.
//
//   node tests/conformance/ts-check-run.cjs                        # report, exit 1 on any mismatch
//   node tests/conformance/ts-check-run.cjs --feature=files --filter=imports --show=5
//   node tests/conformance/ts-check-run.cjs --feature=diagnostics --show=0  # only the counts
//   FRESH=1 node tests/conformance/ts-check-run.cjs --feature=quickinfo    # asked before diagnostics
//
// Requires: cargo.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const readline = require('node:readline');
const { spawn, execFileSync } = require('node:child_process');
const { load } = require('../../scripts/ts-pinned.cjs');
const { libFiles } = require('./ts-parse-cases.cjs');

const ROOT = path.resolve(__dirname, '../..');
const option = (name, fallback) => {
  const arg = process.argv.find((a) => a.startsWith(`--${name}=`));
  return arg ? arg.slice(name.length + 3) : fallback;
};
const ONLY = option('feature', null);
// Ask before the file's diagnostics have been computed, as happens right after a keystroke.
const FRESH = !!process.env.FRESH;
const FILTER = option('filter', null);
const SHOW = Number(option('show', 10));

const LIBS = Object.fromEntries(libFiles().map((f) => [f.fileName.slice(1), f.source]));

// `getDefaultLibFileName` of Monaco's worker.
function defaultLib(options) {
  switch (options.target) {
    case 99:
      if ('lib.esnext.full.d.ts' in LIBS) return 'lib.esnext.full.d.ts';
    // falls through
    default: {
      const es = `lib.es${2013 + (options.target || 99)}.full.d.ts`;
      return es in LIBS ? es : 'lib.es6.d.ts';
    }
    case 1:
    case 0:
      return 'lib.d.ts';
  }
}

function service(ts, c) {
  const options = { allowNonTsExtensions: true, target: 99, ...c.options };
  const files = new Map(c.files);
  const text = (name) => files.get(name) ?? (name in LIBS ? LIBS[name] : LIBS[`lib.${name}.d.ts`]);
  return ts.createLanguageService({
    getCompilationSettings: () => options,
    getScriptFileNames: () => c.files.map(([name]) => name),
    getScriptVersion: () => '1',
    getScriptSnapshot: (name) => (text(name) === undefined ? undefined : ts.ScriptSnapshot.fromString(text(name))),
    getScriptKind: (name) => ({ ts: 3, tsx: 4, js: 1, jsx: 2 })[name.slice(name.lastIndexOf('.') + 1)] ?? (options.allowJs ? 1 : 3),
    getCurrentDirectory: () => '',
    getDefaultLibFileName: defaultLib,
    fileExists: (name) => text(name) !== undefined,
    readFile: text,
  });
}

// `[code, category, start, length, message, related, file, unnecessary, deprecated]`.
function diagnostic(ts, d) {
  return [d.code, d.category, d.start ?? null, d.length ?? null, ts.flattenDiagnosticMessageText(d.messageText, '\n'),
    (d.relatedInformation ?? []).map((r) => diagnostic(ts, r)), d.file?.fileName ?? null,
    d.reportsUnnecessary ? 1 : 0, d.reportsDeprecated ? 1 : 0];
}

// The starts of the names of a file and of the keywords that lead somewhere.
function namePositions(ts, file) {
  const source = file.text;
  const kinds = new Set([ts.SyntaxKind.Identifier, ts.SyntaxKind.PrivateIdentifier, ts.SyntaxKind.ThisKeyword,
    ts.SyntaxKind.SuperKeyword, ts.SyntaxKind.StringLiteral, ts.SyntaxKind.ThisType]);
  const keywords = new Set([ts.SyntaxKind.ReturnStatement, ts.SyntaxKind.AwaitExpression, ts.SyntaxKind.YieldExpression,
    ts.SyntaxKind.CaseClause, ts.SyntaxKind.DefaultClause]);
  const positions = [];
  const visit = (node) => {
    if (kinds.has(node.kind) || keywords.has(node.kind)) positions.push(node.getStart(file));
    if (node.kind === ts.SyntaxKind.Constructor) positions.push(source.indexOf('constructor', node.getStart(file)));
    ts.forEachChild(node, visit);
  };
  visit(file);
  return positions;
}

const compare = (a, b) => (a < b ? -1 : a > b ? 1 : 0);

const INLAY_ALL = {
  includeInlayParameterNameHints: 'all',
  includeInlayParameterNameHintsWhenArgumentMatchesName: true,
  includeInlayFunctionParameterTypeHints: true,
  includeInlayVariableTypeHints: true,
  includeInlayPropertyDeclarationTypeHints: true,
  includeInlayFunctionLikeReturnTypeHints: true,
  includeInlayEnumMemberValueHints: true,
};
// The same mixes, in the same order, as ts-check-dump.rs has.
const INLAY_PREFERENCES = [
  INLAY_ALL,
  { ...INLAY_ALL, includeInlayParameterNameHints: 'literals', includeInlayParameterNameHintsWhenArgumentMatchesName: false, includeInlayVariableTypeHintsWhenTypeMatchesName: false },
  { ...INLAY_ALL, interactiveInlayHints: true },
  { includeInlayParameterNameHints: 'none' },
];

// A short stand-in for a long list: FNV-1a over its UTF-16 units.
function fnv(text) {
  let hash = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) hash = Math.imul(hash ^ text.charCodeAt(i), 0x01000193) >>> 0;
  return hash.toString(16);
}

// Where tokens end, inside and after names, inside strings and comments: at most 120 a file, spread
// over the whole of it.
function completionPositions(ts, file) {
  const positions = new Set();
  const visit = (node) => {
    const children = node.getChildren(file);
    if (!children.length) {
      const start = node.getStart(file);
      const end = node.getEnd();
      positions.add(end);
      if (end - start > 1) positions.add(start + 1);
      if (file.text[end] === ' ' || file.text[end] === '\n') positions.add(end + 1);
      return;
    }
    children.forEach(visit);
  };
  visit(file);
  const comment = /\/\*\*?|\/\/|@\w*/g;
  for (let m; (m = comment.exec(file.text)); ) positions.add(m.index + m[0].length);
  const all = [...positions].filter((p) => p <= file.text.length).sort((a, b) => a - b);
  const step = Math.max(1, all.length / 120);
  const chosen = [];
  for (let i = 0; i < all.length; i += step) chosen.push(all[Math.floor(i)]);
  return chosen;
}

// The entries whose details are asked for: a few that are not globals, and one global.
function detailSample(entries) {
  const near = entries.map((e, i) => [e, i]).filter(([e]) => e.sortText !== '15');
  const chosen = near.filter((_, i) => i % Math.max(1, Math.floor(near.length / 4)) === 0).slice(0, 4).map(([, i]) => i);
  if (entries.length) chosen.push((entries.length * 7) % entries.length === 0 ? Math.floor(entries.length / 2) : 0);
  return chosen;
}

// The positions after each bracket, comma and backquote, and before each closing one; after a
// trigger character also as typed.
function signaturePositions(text) {
  const positions = new Map();
  const add = (pos, typed) => positions.set(`${pos}${typed}`, [pos, typed]);
  for (let i = 0; i < text.length && positions.size < 400; i++) {
    const c = text[i];
    if ('(,<`{'.includes(c)) add(i + 1, '');
    if (')>`}'.includes(c)) add(i, '');
    if (c === '(' || c === ',') add(i + 1, c);
  }
  add(text.length, '');
  return [...positions.values()];
}

// The starts of every identifier, literal and keyword of a file.
function tokenPositions(ts, file) {
  const positions = new Set();
  const visit = (node) => {
    const children = node.getChildren(file);
    if (!children.length) {
      if (node.kind >= ts.SyntaxKind.NumericLiteral && node.kind <= ts.SyntaxKind.TemplateTail || node.kind >= ts.SyntaxKind.Identifier && node.kind <= ts.SyntaxKind.LastKeyword) {
        positions.add(node.getStart(file));
      }
      return;
    }
    children.filter((child) => child.kind < ts.SyntaxKind.FirstJSDocNode || child.kind > ts.SyntaxKind.LastJSDocNode).forEach(visit);
  };
  visit(file);
  return [...positions].sort((a, b) => a - b);
}

const span = (r) => `${r.fileName.split('/').pop()}@${r.textSpan.start}+${r.textSpan.length}${r.isWriteAccess ? 'w' : ''}`;

// One line for every token of every file.
function atPositions(ts, c, answer) {
  const s = service(ts, c);
  const program = s.getProgram();
  c.positions = undefined;
  return JSON.stringify(c.files.map(([name]) => {
    const file = program.getSourceFile(name);
    if (!file) {
      (c.positions ??= []).push('');
      return [];
    }
    if (!FRESH) s.getSemanticDiagnostics(name);
    const positions = tokenPositions(ts, file);
    (c.positions ??= []).push(positions.join(','));
    return positions.map((pos) => {
      try {
        return `${pos}:${answer(s, name, pos)}`;
      } catch (e) {
        return `${pos}:throws`;
      }
    });
  }));
}

const FEATURES = {
  // `getCompilerOptionsDiagnostics`.
  options: {
    cases: () => require('./ts-check-options.cjs')(),
    expected: (ts, c) => JSON.stringify(service(ts, c).getCompilerOptionsDiagnostics().map((d) => diagnostic(ts, d))),
  },
  diagnostics: {
    // With the errors of the declaration files, where one is asked for.
    cases: () => [...cases(), ...require('./ts-check-snippets.cjs')(), ...require('./ts-check-stress.cjs')(), ...require('./ts-check-generics.cjs')(), ...require('./ts-check-real.cjs')(), ...require('./ts-check-js.cjs')(), ...require('./ts-check-gaps.cjs')(), ...require('./ts-check-regex.cjs')(), ...require('./ts-check-declarations.cjs')().filter((c) => /error-|import-type/.test(c.name))],
    expected: (ts, c) => {
      const s = service(ts, c);
      return JSON.stringify(c.files.map(([name]) => s.getSemanticDiagnostics(name).map((d) => diagnostic(ts, d))));
    },
  },
  suggestions: {
    cases: () => [...cases(), ...require('./ts-check-snippets.cjs')(), ...require('./ts-check-stress.cjs')(), ...require('./ts-check-generics.cjs')(), ...require('./ts-check-real.cjs')(), ...require('./ts-check-js.cjs')(), ...require('./ts-check-gaps.cjs')()],
    expected: (ts, c) => {
      const s = service(ts, c);
      return JSON.stringify(c.files.map(([name]) => s.getSuggestionDiagnostics(name).map((d) => diagnostic(ts, d))));
    },
  },
  // What every name refers to and its type: the ground under hover, definitions and references.
  locations: {
    cases: () => [...cases(), ...require('./ts-check-snippets.cjs')(), ...require('./ts-check-stress.cjs')(), ...require('./ts-check-generics.cjs')(), ...require('./ts-check-real.cjs')(), ...require('./ts-check-js.cjs')(), ...require('./ts-check-gaps.cjs')()],
    expected: (ts, c) => {
      const s = service(ts, c);
      const program = s.getProgram();
      const checker = program.getTypeChecker();
      return JSON.stringify(c.files.map(([name]) => {
        const file = program.getSourceFile(name);
        if (!file) return [];
        checker.getDiagnostics(file);
        const kinds = new Set([ts.SyntaxKind.Identifier, ts.SyntaxKind.PrivateIdentifier, ts.SyntaxKind.ThisKeyword,
          ts.SyntaxKind.SuperKeyword, ts.SyntaxKind.StringLiteral, ts.SyntaxKind.NumericLiteral,
          ts.SyntaxKind.PropertyAccessExpression, ts.SyntaxKind.Constructor, ts.SyntaxKind.ThisType]);
        const out = [];
        const visit = (node) => {
          if (kinds.has(node.kind)) {
            const symbol = checker.getSymbolAtLocation(node);
            const type = checker.getTypeAtLocation(node);
            let line = `${node.pos}:`;
            if (symbol) line += `${checker.symbolToString(symbol)}:${symbol.flags}:`;
            line += checker.typeToString(type);
            if (symbol && symbol.flags & ts.SymbolFlags.Value) line += `:${checker.typeToString(checker.getTypeOfSymbolAtLocation(symbol, node))}`;
            out.push(line);
          }
          ts.forEachChild(node, visit);
        };
        visit(file);
        return out;
      }));
    },
  },
  // Hover at every name: kind, modifiers, span, text, documentation and tags.
  quickinfo: {
    cases: () => [...cases(), ...require('./ts-check-snippets.cjs')(), ...require('./ts-check-stress.cjs')(), ...require('./ts-check-hover.cjs')(), ...require('./ts-check-generics.cjs')(), ...require('./ts-check-real.cjs')(), ...require('./ts-check-js.cjs')(), ...require('./ts-check-gaps.cjs')()],
    expected: (ts, c) => {
      const s = service(ts, c);
      const program = s.getProgram();
      const join = (parts) => (parts ?? []).map((p) => p.text).join('');
      return JSON.stringify(c.files.map(([name, source]) => {
        const file = program.getSourceFile(name);
        if (!file) return [];
        // The editor has asked for diagnostics by the time anyone hovers.
        if (!FRESH) s.getSemanticDiagnostics(name);
        return namePositions(ts, file).map((pos) => {
          const info = s.getQuickInfoAtPosition(name, pos);
          if (!info) return `${pos}:none`;
          const tags = (info.tags ?? []).map((t) => t.name + (t.text ? `<${t.text.map((p) => p.text).join('¦')}>` : '')).join(';');
          return `${pos}:${info.textSpan.start}+${info.textSpan.length}:${info.kind}:${info.kindModifiers}|${join(info.displayParts)}|${join(info.documentation)}|${tags}`;
        });
      }));
    },
  },
  // Go to definition at every name and at the keywords that have one.
  definition: {
    cases: () => FEATURES.quickinfo.cases(),
    expected: (ts, c) => {
      const s = service(ts, c);
      const program = s.getProgram();
      return JSON.stringify(c.files.map(([name]) => {
        const file = program.getSourceFile(name);
        if (!file) return [];
        if (!FRESH) s.getSemanticDiagnostics(name);
        return namePositions(ts, file).map((pos) => {
          const found = s.getDefinitionAtPosition(name, pos) ?? [];
          return `${pos}:${found.map((d) => `${d.fileName.split('/').pop()}@${d.textSpan.start}+${d.textSpan.length}`).join(' ')}`;
        });
      }));
    },
  },
  // Find references at every name and keyword.
  references: {
    cases: () => [...FEATURES.quickinfo.cases(), ...require('./ts-check-references.cjs')()],
    expected: (ts, c) => atPositions(ts, c, (s, name, pos) => (s.getReferencesAtPosition(name, pos) ?? []).map(span).join(' ')),
  },
  // What renaming at every name and keyword would change.
  rename: {
    cases: () => FEATURES.references.cases(),
    expected: (ts, c) => atPositions(ts, c, (s, name, pos) => {
      const info = s.getRenameInfo(name, pos, { allowRenameOfImportPath: false });
      if (!info.canRename) return info.localizedErrorMessage;
      const locations = (s.findRenameLocations(name, pos, false, false, false) ?? []).map(span).join(' ');
      return `${info.triggerSpan.start}+${info.triggerSpan.length}:${info.kind}:${info.kindModifiers}|${info.displayName}|${info.fullDisplayName}|${locations}`;
    }),
  },
  // The highlights in the shown file at every name and keyword.
  highlights: {
    cases: () => FEATURES.references.cases(),
    expected: (ts, c) => atPositions(ts, c, (s, name, pos) => (s.getDocumentHighlights(name, pos, [name]) ?? [])
      .flatMap((d) => d.highlightSpans)
      .map((h) => `${h.textSpan.start}+${h.textSpan.length}${h.kind === 'reference' ? '' : h.kind === 'writtenReference' ? 'w' : 'n'}`)
      .join(' ')),
  },
  // Inlay hints over the whole file and over its middle, with the preferences in a few mixes.
  inlayhints: {
    cases: () => [...FEATURES.quickinfo.cases(), ...require('./ts-check-inlay.cjs')()],
    expected: (ts, c) => {
      const s = service(ts, c);
      const program = s.getProgram();
      return JSON.stringify(c.files.map(([name, source]) => {
        if (!program.getSourceFile(name)) return [];
        if (!FRESH) s.getSemanticDiagnostics(name);
        const spans = [[0, source.length], [source.length >> 2, source.length >> 1]];
        return INLAY_PREFERENCES.flatMap((preferences, p) => spans.map(([start, length], n) => {
          const hints = s.provideInlayHints(name, { start, length }, preferences);
          return `${p}.${n}:${hints.map((h) => `${h.position}${h.kind[0]}${h.text}`).join('¦')}`;
        }));
      }));
    },
  },
  // Signature help at and around every bracket and comma, asked for and set off by typing.
  signaturehelp: {
    cases: () => [...cases(), ...require('./ts-check-snippets.cjs')(), ...require('./ts-check-stress.cjs')(), ...require('./ts-check-hover.cjs')(), ...require('./ts-check-signature.cjs')(), ...require('./ts-check-js.cjs')(), ...require('./ts-check-gaps.cjs')()],
    expected: (ts, c) => {
      const s = service(ts, c);
      const program = s.getProgram();
      const join = (parts) => (parts ?? []).map((p) => p.text).join('');
      return JSON.stringify(c.files.map(([name]) => {
        const file = program.getSourceFile(name);
        if (!file) return [];
        if (!FRESH) s.getSemanticDiagnostics(name);
        const out = [];
        for (const [pos, typed] of signaturePositions(file.text)) {
          const triggerReason = typed ? { kind: 'characterTyped', triggerCharacter: typed } : { kind: 'invoked' };
          const help = s.getSignatureHelpItems(name, pos, { triggerReason });
          if (!help) {
            out.push(`${pos}${typed}:none`);
            continue;
          }
          const items = help.items.map((item) => `${join(item.prefixDisplayParts)}¦${item.parameters.map((p) => `${join(p.displayParts)}⟨${join(p.documentation)}⟩`).join('¦')}¦${join(item.suffixDisplayParts)}⟨${join(item.documentation)}⟩`);
          out.push(`${pos}${typed}:${help.selectedItemIndex}/${help.argumentIndex} ${items.join(' ‖ ')}`);
        }
        return out;
      }));
    },
  },
  // The completion list at and around every token, and the details of some of its entries.
  completions: {
    cases: () => [...cases(), ...require('./ts-check-snippets.cjs')(), ...require('./ts-check-stress.cjs')(), ...require('./ts-check-hover.cjs')(), ...require('./ts-check-signature.cjs')(), ...require('./ts-check-completion.cjs')(), ...require('./ts-check-js.cjs')(), ...require('./ts-check-gaps.cjs')()],
    expected: (ts, c) => {
      const s = service(ts, c);
      const program = s.getProgram();
      const join = (parts) => (parts ?? []).map((p) => p.text).join('');
      c.positions = undefined;
      return JSON.stringify(c.files.map(([name]) => {
        const file = program.getSourceFile(name);
        if (!file) {
          (c.positions ??= []).push('');
          return [];
        }
        if (!FRESH) s.getSemanticDiagnostics(name);
        const out = [];
        const positions = completionPositions(ts, file);
        (c.positions ??= []).push(positions.join(','));
        for (const pos of positions) {
          const info = s.getCompletionsAtPosition(name, pos, undefined);
          const entries = [...(info?.entries ?? [])].sort((a, b) => compare(a.sortText, b.sortText) || compare(a.name, b.name));
          const lines = entries.map((e) => `${e.name}|${e.kind}|${e.kindModifiers ?? ''}|${e.sortText}|${e.replacementSpan ? `${e.replacementSpan.start}+${e.replacementSpan.length}` : ''}`);
          out.push(`${pos}:${entries.length}:${process.env.FULL ? lines.join(' ') : fnv(lines.join('\n'))}`);
          for (const i of detailSample(entries)) {
            const d = s.getCompletionEntryDetails(name, pos, entries[i].name, undefined, undefined, undefined, undefined);
            const tags = (d?.tags ?? []).map((t) => t.name + (t.text ? `<${t.text.map((p) => p.text).join('¦')}>` : '')).join(';');
            out.push(d ? `${pos}?${d.name}|${d.kind}|${d.kindModifiers}|${join(d.displayParts)}|${join(d.documentation)}|${tags}` : `${pos}?none`);
          }
        }
        return out;
      }));
    },
  },
  // The quick fixes of every type error and suggestion, of the fixes the port has.
  codefixes: {
    cases: () => process.env.WIDE ? corpus() : process.env.MORE_CASES ? require(process.env.MORE_CASES)() : [...cases(), ...require('./ts-check-snippets.cjs')(), ...require('./ts-check-stress.cjs')(), ...require('./ts-check-js.cjs')(), ...require('./ts-check-gaps.cjs')(), ...require('./ts-check-fixes.cjs')(), ...require('./ts-check-isolated.cjs')()],
    expected: (ts, c) => {
      const s = service(ts, c);
      const program = s.getProgram();
      return JSON.stringify(c.files.map(([name]) => {
        if (!program.getSourceFile(name)) return [];
        const list = [...s.getSyntacticDiagnostics(name), ...s.getSemanticDiagnostics(name), ...s.getSuggestionDiagnostics(name)];
        return list.map((d) => {
          const fixes = s.getCodeFixesAtPosition(name, d.start, d.start + d.length, [d.code], { tabSize: 4, indentSize: 4 }, {});
          for (const f of fixes) if (!PORTED_FIXES.has(f.fixName)) unported.set(f.fixName, (unported.get(f.fixName) ?? 0) + 1);
          return `${d.start}:${d.length}:${d.code}` + fixes.filter((f) => PORTED_FIXES.has(f.fixName))
            .map((f) => ` [${f.fixName}|${f.description}${f.changes.map((x) => `|${x.fileName}${x.textChanges.map((t) => `;${t.span.start}+${t.span.length}=${t.newText}`).join('')}`).join('')}${(f.commands ?? []).map((m) => `|${m.type} ${m.file} ${m.packageName}`).join('')}]`).join('');
        });
      }));
    },
  },
  // The JavaScript of each file, as `getEmitOutput` writes it.
  emit: {
    cases: () => require('./ts-check-emit.cjs')(),
    expected: (ts, c) => {
      const s = service(ts, c);
      const program = s.getProgram();
      return JSON.stringify(c.files.map(([name]) => {
        if (!program.getSourceFile(name)) return [1, [], []];
        // Not options of the compiler: what `getEmitOutput` is asked for.
        const output = s.getEmitOutput(name, c.options?.askOnlyDts, c.options?.askForceDts);
        const why = (output.diagnostics ?? []).map((d) => diagnostic(ts, d));
        return [output.emitSkipped ? 1 : 0, output.outputFiles.map((f) => [f.name, f.text, f.writeByteOrderMark ? 1 : 0]), why];
      }));
    },
  },
  files: {
    expected: (ts, c) => service(ts, c).getProgram().getSourceFiles().map((f) => f.fileName).join(' '),
  },
  globals: {
    expected: (ts, c) => {
      const program = service(ts, c).getProgram();
      const file = [...program.getSourceFiles()].reverse().find((f) => !ts.isExternalModule(f));
      if (!file) throw new Error('no script');
      // The global scope, seen from the end of a script.
      const symbols = program.getTypeChecker().getSymbolsInScope(file.endOfFileToken, ts.SymbolFlags.All);
      return symbols.map((s) => `${ts.unescapeLeadingUnderscores(s.escapedName)}:${s.flags >>> 0}:${s.declarations?.length ?? 0}`).sort().join(' ');
    },
  },
};

// The quick fixes the port answers, and how often the pinned compiler offers one it does not.
const PORTED_FIXES = new Set(['add-annotation', 'add-type-assertion', 'extract-expression', 'fixUnreferenceableDecoratorMetadata', 'fixCannotFindModule', 'addMissingAsync', 'classSuperMustPrecedeThisAccess', 'fixConvertToMappedObjectType', 'addMissingResolutionModeImportAttribute', 'fixPropertyOverrideAccessor', 'convertToEsModule', 'convertToAsyncFunction', 'convertFunctionToEs6Class', 'deleteUnmatchedParameter', 'renameUnmatchedParameter', 'returnValueCorrect', 'invalidImportSyntax', 'fixImplicitThis', 'convertLiteralTypeToMappedType', 'addMissingConst', 'fixNaNEquality', 'extendsInterfaceBecomesImplements', 'fixPropertyAssignment',
  'forgottenThisPropertyAccess', 'unusedIdentifier', 'fixUnreachableCode', 'fixUnusedLabel', 'fixMissingCallParentheses', 'spelling',
  'useBigintLiteral', 'removeAccidentalCallParentheses', 'removeUnnecessaryAwait', 'fixConvertConstToLet',
  'addMissingAwait', 'addMissingAwaitToInitializer', 'fixAwaitInSyncFunction', 'disableJsDiagnostics',
  'addConvertToUnknownForNonOverlappingTypes', 'addMissingDeclareProperty', 'addMissingInvocationForDecorator', 'wrapDecoratorInParentheses',
  'addNameToNamelessParameter', 'correctQualifiedNameToIndexedAccessType', 'fixOverrideModifier', 'fixNoPropertyAccessFromIndexSignature',
  'fixIncorrectNamedTupleSyntax', 'addMissingNewOperator', 'fixAddModuleReferTypeMissingTypeof', 'fixExpectedComma', 'strictClassInitialization', 'import', 'fixMissingMember', 'fixMissingFunctionDeclaration',
  'fixMissingProperties', 'inferFromUsage', 'addEmptyExportDeclaration',
  'constructorForDerivedNeedSuperCall', 'fixReturnTypeInAsyncFunction', 'addVoidToPromise', 'jdocTypes', 'addMissingConstraint',
  'fixClassIncorrectlyImplementsInterface', 'fixClassDoesntImplementInheritedAbstractMember',
  'addMissingParam', 'addOptionalParam', 'annotateWithTypeFromJSDoc',
  'requireInTs', 'convertTypedefToType', 'addOptionalPropertyUndefined',
  'fixMissingAttributes', 'useDefaultImport', 'wrapJsxInFragment', 'fixInvalidJsxCharacters_htmlEntity', 'fixInvalidJsxCharacters_expression', 'convertToTypeOnlyExport', 'convertToTypeOnlyImport', 'splitTypeOnlyImport', 'fixImportNonExportedMember']);
const unported = new Map();

// Wider sources, checked only when asked for by name: each gap in the port shows as a crash.
function corpus() {
  const { monacoFiles, snippets, mutations, hangsTypeScript } = require('./ts-parse-cases.cjs');
  const one = (name, ext, source) => ({ name, files: [[`file:///main.${ext}`, source]] });
  const checked = require('./ts-check-snippets.cjs')().filter((c) => c.files.length === 1);
  const samples = checked.map((c) => ({ name: c.name, fileName: '/main.ts', source: c.files[0][1] }));
  return [
    ...monacoFiles().filter((f) => f.fileName.endsWith('.d.ts')).map((f) => one(f.name, 'd.ts', f.source)),
    ...snippets().filter((s) => /\.tsx?$/.test(s.fileName)).map((s) => one(s.name, s.fileName.split('.').pop(), s.source)),
    ...mutations(samples, 11, Number(option('mutations', 600))).filter((m) => !hangsTypeScript(m.source) && m.source.isWellFormed()).map((m, i) => one(`${i}:${m.name}`, 'ts', m.source)),
  ];
}
FEATURES.corpus = { onDemand: true, cases: corpus, expected: FEATURES.diagnostics.expected };
// Declaration files, their maps and the errors they report.
FEATURES.declarations = { cases: () => [...require('./ts-check-declarations.cjs')(), ...require('./ts-check-js-declarations.cjs')()], expected: FEATURES.emit.expected };

function cases() {
  return require('./ts-check-cases.cjs')();
}

function manifest(dir, libDir, feature, c, i) {
  const roots = c.files.map(([name, source], j) => {
    const file = path.join(dir, `${i}-${j}`);
    fs.writeFileSync(file, source);
    return `${name}=${file}`;
  });
  const options = Object.entries(c.options ?? {}).map(([k, v]) => `${k}=${v !== null && typeof v === 'object' && !Array.isArray(v) ? JSON.stringify(v) : v}`).join('&');
  return `${feature}\t${options}\t${roots.join('&')}\t${libDir}${c.positions ? `\t${c.positions.join('/')}` : ''}\n`;
}

/** Runs the port over the cases, restarting it past a case that crashes it. */
async function runPort(binary, lines) {
  const results = [];
  let next = 0;
  while (next < lines.length) {
    const child = spawn(binary, [], { stdio: ['pipe', 'pipe', 'pipe'] });
    let stderr = '';
    child.stderr.on('data', (d) => (stderr = (stderr + d).slice(-2000)));
    child.stdin.on('error', () => {});
    const out = readline.createInterface({ input: child.stdout });
    let pending = next;
    out.on('line', (line) => results.push(line) && pending++);
    const done = new Promise((resolve) => child.on('close', resolve));
    child.stdin.end(lines.slice(next).join(''));
    const code = await done;
    next = results.length;
    if (next < lines.length) {
      const panic = /panicked at [^\n]*\n([^\n]*)/.exec(stderr);
      results.push(`crash ${code}: ${panic ? panic[1] : stderr.split('\n')[0]}`);
      next++;
    }
  }
  return results;
}

async function main() {
  execFileSync('cargo', ['build', '--release', '-q', '-p', 'ferroedit-ts-checker', '--bin', 'ts-check-dump'], { cwd: ROOT, stdio: 'inherit' });
  const binary = path.join(process.env.CARGO_TARGET_DIR || path.join(ROOT, 'target'), 'release/ts-check-dump');
  const ts = await load();
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ts-check-'));
  const libDir = path.join(dir, 'lib');
  fs.mkdirSync(libDir);
  for (const [name, source] of Object.entries(LIBS)) fs.writeFileSync(path.join(libDir, name), source);

  let failed = 0;
  const failures = [];
  try {
    for (const [name, feature] of Object.entries(FEATURES)) {
      if (ONLY ? ONLY !== name : feature.onDemand) continue;
      const all = (feature.cases ?? cases)().filter((c) => !FILTER || c.name.includes(FILTER));
      const expected = [];
      const lines = [];
      const run = [];
      let skipped = 0;
      for (const c of all) {
        let value;
        try {
          value = feature.expected(ts, c);
        } catch (e) {
          if (process.env.WHY) console.log(c.name, String(e && e.stack).slice(0, 600));
          skipped++;
          continue;
        }
        lines.push(manifest(dir, libDir, name === 'corpus' ? 'diagnostics' : name === 'declarations' ? 'emit' : name, c, run.length));
        expected.push(value);
        run.push(c);
      }
      const got = await runPort(binary, lines);
      const bad = run.map((c, i) => [c, expected[i], got[i]]).filter(([, e, g]) => e !== g);
      // `DUMP=dir` keeps both sides of every failing case.
      if (process.env.DUMP) {
        for (const [c, e, g] of bad) {
          fs.writeFileSync(path.join(process.env.DUMP, `${name}-${c.name.replace(/[^\w-]/g, '_')}.json`), JSON.stringify([e, g]));
          fs.writeFileSync(path.join(process.env.DUMP, `${name}-${c.name.replace(/[^\w-]/g, '_')}.src`), JSON.stringify(c.files));
        }
      }
      for (const [c, e, g] of bad.slice(0, SHOW)) {
        console.log(`--- ${name} ${c.name}`);
        for (const [file, source] of c.files) console.log(`// ${file}\n${source.length > 600 ? `${source.slice(0, 600)}…` : source}`);
        if (['locations', 'quickinfo', 'definition', 'signaturehelp', 'completions', 'references', 'rename', 'highlights', 'inlayhints', 'codefixes'].includes(name) && g.startsWith('[')) {
          // Each place that differs, with what both sides say about it.
          const [left, right] = [JSON.parse(e), JSON.parse(g)];
          let shown = 0;
          for (let f = 0; f < left.length; f++) {
            const [a, b] = [left[f], right[f] ?? []];
            for (let n = 0; n < Math.max(a.length, b.length) && shown < 6; n++) {
              if (a[n] === b[n]) continue;
              const pos = parseInt(a[n] ?? b[n], 10);
              const [fileName, text] = c.files[f];
              console.log(`${fileName.slice(8)} at ${pos} ${JSON.stringify(text.slice(Math.max(0, pos - 20), pos))} ▸ ${JSON.stringify(text.slice(pos, pos + 30))}\n  ts   ${a[n]}\n  rust ${b[n]}`);
              shown++;
            }
          }
          continue;
        }
        let at = 0;
        while (at < e.length && e[at] === g[at]) at++;
        console.log(`at ${at}\nexpected …${String(e).slice(Math.max(0, at - 200), at + 400)}\n     got …${String(g).slice(Math.max(0, at - 200), at + 400)}`);
      }
      const crashes = new Map();
      for (const [, , g] of bad) {
        if (g.startsWith('crash')) crashes.set(g, (crashes.get(g) ?? 0) + 1);
      }
      for (const [crash, count] of [...crashes].sort((a, b) => b[1] - a[1]).slice(0, SHOW)) console.log(`${count}× ${crash}`);
      console.log(`${name}: ${run.length - bad.length}/${run.length} match${skipped ? `, ${skipped} skipped` : ''}`);
      if (name === 'codefixes' && unported.size) console.log(`fixes not ported, and how often offered: ${[...unported].sort((a, b) => b[1] - a[1]).map(([f, n]) => `${f} ${n}`).join(', ')}`);
      failed += bad.length;
      if (bad.length) failures.push(`${name} ${bad.length}: ${bad.slice(0, 5).map(([c]) => c.name).join(', ')}${bad.length > 5 ? ', ...' : ''}`);
    }
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
  // Last, where the end of a long log still shows it.
  if (failed) console.log(`mismatched: ${failures.join('; ')}`);
  process.exit(failed ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
