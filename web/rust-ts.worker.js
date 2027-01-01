// The TypeScript worker with the Rust language service in place of typescriptServices.js. It
// answers the methods of Monaco's tsWorker.js over the same protocol and lib files, and is what
// the `typescript` and `javascript` workers are unless the page names its own (workers.js).

import { initialize } from './pinned/vs/internal/common/initialize.js';
import { libFileMap } from './pinned/vs/languages/features/typescript/lib/lib.js';
import initSyntax, * as syntax from './pkg-ts-syntax/ferroedit_ts_wasm_syntax.js';

const collator = new Intl.Collator(undefined, { usage: 'sort', sensitivity: 'variant', numeric: true });
const compare = (a, b) => collator.compare(a, b);

// The checker is loaded by the first request that needs types.
let checkerModule = null;
function loadChecker() {
  checkerModule ??= import('./pkg-ts/ferroedit_ts_wasm.js').then(async (module) => {
    await module.default();
    return module;
  });
  return checkerModule;
}

const syntaxReady = initSyntax();

function fileNameIsLib(resource) {
  if (typeof resource === 'string') {
    return /^file:\/\/\//.test(resource) ? !!libFileMap[resource.substr(8)] : false;
  }
  return resource.path.indexOf('/lib.') === 0 && !!libFileMap[resource.path.slice(1)];
}

/** `FormatCodeSettings`, as the settings' names and values in turn. */
function pairs(object) {
  const out = [];
  for (const [name, value] of Object.entries(object ?? {})) {
    if (value === undefined || value === null) continue;
    if (Array.isArray(value)) out.push(name, value.join(','));
    else if (typeof value !== 'object') out.push(name, String(value));
    // `paths` is an object of lists.
    else out.push(name, JSON.stringify(value));
  }
  return out;
}

function inlayFlags(preferences) {
  const names = preferences.includeInlayParameterNameHints;
  return (names === 'literals' ? 1 : 0)
    | (names === 'all' ? 2 : 0)
    | (preferences.includeInlayParameterNameHintsWhenArgumentMatchesName ? 4 : 0)
    | (preferences.includeInlayFunctionParameterTypeHints ? 8 : 0)
    | (preferences.includeInlayVariableTypeHints ? 16 : 0)
    | (preferences.includeInlayVariableTypeHintsWhenTypeMatchesName === false ? 32 : 0)
    | (preferences.includeInlayPropertyDeclarationTypeHints ? 64 : 0)
    | (preferences.includeInlayFunctionLikeReturnTypeHints ? 128 : 0)
    | (preferences.includeInlayEnumMemberValueHints ? 256 : 0)
    | (preferences.interactiveInlayHints ? 512 : 0);
}

const parse = (json) => (json === undefined ? undefined : JSON.parse(json));

class RustTypeScriptWorker {
  constructor(ctx, createData) {
    this._ctx = ctx;
    this._compilerOptions = createData.compilerOptions;
    this._extraLibs = createData.extraLibs ?? Object.create(null);
    this._inlayHintsOptions = createData.inlayHintsOptions;
    this._service = null;
    this._configured = false;
    this._versions = new Map();
  }

  _getModel(fileName) {
    for (const model of this._ctx.getMirrorModels()) {
      const uri = model.uri;
      if (uri.toString() === fileName || uri.toString(true) === fileName) return model;
    }
    return null;
  }

  getScriptFileNames() {
    const models = this._ctx.getMirrorModels()
      .map((model) => model.uri)
      .filter((uri) => !fileNameIsLib(uri))
      .map((uri) => uri.toString());
    return models.concat(Object.keys(this._extraLibs));
  }

  _getScriptText(fileName) {
    const model = this._getModel(fileName);
    const libized = `lib.${fileName}.d.ts`;
    if (model) return model.getValue();
    if (fileName in libFileMap) return libFileMap[fileName];
    if (libized in libFileMap) return libFileMap[libized];
    if (fileName in this._extraLibs) return this._extraLibs[fileName].content;
    return undefined;
  }

  _version(fileName) {
    const model = this._getModel(fileName);
    if (model) return `m${model.version}`;
    if (fileName in this._extraLibs) return `x${this._extraLibs[fileName].version}`;
    return '';
  }

  _options() {
    return this._compilerOptions ?? {};
  }

  _scriptKind(fileName) {
    switch (fileName.substr(fileName.lastIndexOf('.') + 1)) {
      case 'ts': return 3;
      case 'tsx': return 4;
      case 'js': return 1;
      case 'jsx': return 2;
      default: return this._options().allowJs ? 1 : 3;
    }
  }

  /** The arguments the syntax module parses a file with, or nothing for a file it lacks. */
  _parseArguments(fileName) {
    const text = this._getScriptText(fileName);
    if (text === undefined) return undefined;
    const options = this._options();
    const detection = options.moduleDetection === 1 || options.moduleDetection === 3
      ? options.moduleDetection
      : (options.jsx === 4 || options.jsx === 5 ? 4 : 0);
    return [fileName, text, this._scriptKind(fileName), options.target ?? 1, detection];
  }

  /** The checker's service, holding the files as they are now. */
  async _checker() {
    const module = await loadChecker();
    if (!this._service) {
      this._service = new module.Service((name) => this._getScriptText(name), compare);
      this._configured = false;
      this._versions.clear();
    }
    if (!this._configured) {
      this._service.configure(pairs(this._options()));
      this._configured = true;
    }
    const roots = this.getScriptFileNames();
    const changed = [];
    const versions = new Map(roots.map((name) => [name, this._version(name)]));
    for (const [name, version] of versions) {
      if (this._versions.get(name) !== version) changed.push(name);
    }
    for (const name of this._versions.keys()) {
      if (!versions.has(name)) changed.push(name);
    }
    this._versions = versions;
    this._service.sync(roots, changed);
    return this._service;
  }

  /** A checker request; a failure in the service drops it, as its state can no longer be trusted. */
  async _ask(fileName, fallback, request) {
    if (fileNameIsLib(fileName)) return fallback;
    const service = await this._checker();
    try {
      return request(service);
    } catch (error) {
      this._service = null;
      console.error(error);
      return fallback;
    }
  }

  async getLibFiles() {
    return libFileMap;
  }

  async getScriptText(fileName) {
    return this._getScriptText(fileName);
  }

  async getSyntacticDiagnostics(fileName) {
    if (fileNameIsLib(fileName)) return [];
    await syntaxReady;
    const args = this._parseArguments(fileName);
    if (!args) return [];
    return JSON.parse(syntax.syntacticDiagnostics(...args, !!this._options().experimentalDecorators));
  }

  getSemanticDiagnostics(fileName) {
    return this._ask(fileName, [], (service) => JSON.parse(service.semanticDiagnostics(fileName)));
  }

  getSuggestionDiagnostics(fileName) {
    return this._ask(fileName, [], (service) => JSON.parse(service.suggestionDiagnostics(fileName)));
  }

  getCompilerOptionsDiagnostics() {
    return this._ask('', [], (service) => JSON.parse(service.compilerOptionsDiagnostics()));
  }

  getCompletionsAtPosition(fileName, position) {
    return this._ask(fileName, undefined, (service) => parse(service.completions(fileName, position)));
  }

  getCompletionEntryDetails(fileName, position, entry) {
    return this._ask(fileName, undefined, (service) => parse(service.completionDetails(fileName, position, entry)));
  }

  getSignatureHelpItems(fileName, position, options) {
    const reason = options?.triggerReason?.kind;
    const trigger = reason === 'characterTyped' ? 1 : reason === 'retrigger' ? 2 : 0;
    return this._ask(fileName, undefined, (service) => parse(service.signatureHelp(fileName, position, trigger)));
  }

  getQuickInfoAtPosition(fileName, position) {
    return this._ask(fileName, undefined, (service) => parse(service.quickInfo(fileName, position)));
  }

  getDocumentHighlights(fileName, position) {
    return this._ask(fileName, undefined, (service) => parse(service.highlights(fileName, position)));
  }

  getDefinitionAtPosition(fileName, position) {
    return this._ask(fileName, undefined, (service) => parse(service.definition(fileName, position)));
  }

  getReferencesAtPosition(fileName, position) {
    return this._ask(fileName, undefined, (service) => parse(service.references(fileName, position, false)));
  }

  async getNavigationTree(fileName) {
    if (fileNameIsLib(fileName)) return undefined;
    await syntaxReady;
    const args = this._parseArguments(fileName);
    return args && JSON.parse(syntax.navigationTree(...args, compare));
  }

  async _format(fileName, key, start, end, options) {
    if (fileNameIsLib(fileName)) return [];
    await syntaxReady;
    const args = this._parseArguments(fileName);
    if (!args) return [];
    return JSON.parse(syntax.formattingEdits(...args, key, start, end, pairs(options)));
  }

  getFormattingEditsForDocument(fileName, options) {
    return this._format(fileName, 'document', 0, 0, options);
  }

  getFormattingEditsForRange(fileName, start, end, options) {
    return this._format(fileName, 'selection', start, end, options);
  }

  getFormattingEditsAfterKeystroke(fileName, position, key, options) {
    return this._format(fileName, key, position, position, options);
  }

  findRenameLocations(fileName, position) {
    return this._ask(fileName, undefined, (service) => parse(service.references(fileName, position, true)));
  }

  getRenameInfo(fileName, position) {
    if (fileNameIsLib(fileName)) {
      return Promise.resolve({ canRename: false, localizedErrorMessage: 'Cannot rename in lib file' });
    }
    return this._ask(fileName, undefined, (service) => parse(service.renameInfo(fileName, position)));
  }

  getEmitOutput(fileName, emitOnlyDtsFiles, forceDtsEmit) {
    const skipped = { outputFiles: [], emitSkipped: true };
    if (fileNameIsLib(fileName)) return Promise.resolve(skipped);
    return this._ask(fileName, skipped, (service) => parse(service.emitOutput(fileName, !!emitOnlyDtsFiles, !!forceDtsEmit)) ?? skipped);
  }

  getCodeFixesAtPosition(fileName, start, end, errorCodes, formatOptions) {
    return this._ask(fileName, [], (service) => parse(service.codeFixes(fileName, start, end, new Uint32Array(errorCodes), pairs(formatOptions))) ?? []);
  }

  async updateExtraLibs(extraLibs) {
    this._extraLibs = extraLibs;
  }

  provideInlayHints(fileName, start, end) {
    const flags = inlayFlags(this._inlayHintsOptions ?? {});
    return this._ask(fileName, [], (service) => parse(service.inlayHints(fileName, start, end - start, flags)) ?? []);
  }
}

/** `create` of Monaco's tsWorker.js, as far as a module worker gets with it. */
function create(ctx, createData) {
  if (createData.customWorkerPath) {
    if (typeof importScripts === 'undefined') {
      console.warn('Monaco is not using webworkers for background tasks, and that is needed to support the customWorkerPath flag');
    } else {
      // A module worker refuses this, as it does under Monaco's own worker.
      self.importScripts(createData.customWorkerPath);
    }
  }
  return new RustTypeScriptWorker(ctx, createData);
}

self.onmessage = () => {
  initialize(create);
};
