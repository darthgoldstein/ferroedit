//! `CompilerOptions`, as far as a language service in the browser reads them, with TypeScript's
//! computed values (`computedOptions` in `utilities.ts`).

/// The options a host sets. `None` is an option that is not set.
#[derive(Clone, Debug, Default)]
pub struct CompilerOptions {
    pub target: Option<u32>,
    pub module: Option<u32>,
    pub module_resolution: Option<u32>,
    pub module_detection: Option<u32>,
    pub jsx: Option<u32>,
    pub lib: Option<Vec<String>>,
    pub types: Option<Vec<String>>,
    pub strict: Option<bool>,
    pub no_implicit_any: Option<bool>,
    pub no_implicit_this: Option<bool>,
    pub strict_null_checks: Option<bool>,
    pub strict_function_types: Option<bool>,
    pub strict_bind_call_apply: Option<bool>,
    pub strict_property_initialization: Option<bool>,
    pub strict_builtin_iterator_return: Option<bool>,
    pub use_unknown_in_catch_variables: Option<bool>,
    pub always_strict: Option<bool>,
    pub allow_js: Option<bool>,
    pub check_js: Option<bool>,
    pub no_lib: bool,
    pub no_resolve: bool,
    pub allow_non_ts_extensions: bool,
    pub experimental_decorators: bool,
    pub emit_decorator_metadata: bool,
    pub es_module_interop: Option<bool>,
    pub allow_synthetic_default_imports: Option<bool>,
    pub isolated_modules: bool,
    pub no_emit: bool,
    pub verbatim_module_syntax: bool,
    pub allow_importing_ts_extensions: bool,
    pub rewrite_relative_import_extensions: bool,
    pub preserve_const_enums: bool,
    pub use_define_for_class_fields: Option<bool>,
    pub exact_optional_property_types: bool,
    pub no_unchecked_indexed_access: bool,
    pub no_property_access_from_index_signature: bool,
    pub no_implicit_returns: bool,
    pub no_implicit_override: bool,
    pub no_error_truncation: bool,
    pub no_unused_locals: bool,
    pub no_unused_parameters: bool,
    pub no_fallthrough_cases_in_switch: bool,
    pub allow_unreachable_code: Option<bool>,
    pub allow_unused_labels: Option<bool>,
    pub no_unchecked_side_effect_imports: bool,
    pub allow_umd_global_access: bool,
    pub resolve_json_module: Option<bool>,
    pub skip_lib_check: bool,
    pub skip_default_lib_check: bool,
    pub max_node_module_js_depth: Option<u32>,
    pub suppress_excess_property_errors: bool,
    pub suppress_implicit_any_index_errors: bool,
    pub no_strict_generic_checks: bool,
    pub downlevel_iteration: bool,
    pub erasable_syntax_only: bool,
    pub import_helpers: bool,
    pub jsx_import_source: Option<String>,
    pub jsx_factory: Option<String>,
    pub jsx_fragment_factory: Option<String>,
    pub react_namespace: Option<String>,
    /// Every option as it was set, for the ones only `verifyCompilerOptions` reads.
    pub written: std::collections::HashMap<String, String>,
}

/// Options nothing but their own verification reads.
const VERIFIED_ONLY: &[&str] = &[
    "baseUrl", "charset", "composite", "customConditions", "declaration", "declarationDir", "declarationMap", "emitBOM",
    "emitDeclarationOnly", "ignoreDeprecations", "importsNotUsedAsValues", "incremental", "inlineSourceMap",
    "inlineSources", "isolatedDeclarations", "keyofStringsOnly", "mapRoot", "noImplicitUseStrict", "out", "outDir",
    "outFile", "paths", "preserveValueImports", "resolvePackageJsonExports", "resolvePackageJsonImports", "rootDir", "rootDirs",
    "sourceMap", "sourceRoot", "suppressOutputPathCheck", "tsBuildInfoFile", "newLine", "removeComments",
    "noEmitHelpers", "noEmitOnError", "stripInternal", "diagnostics", "forceConsistentCasingInFileNames",
];

pub const TARGET_ES3: u32 = 0;
pub const TARGET_ES5: u32 = 1;
pub const TARGET_ES2015: u32 = 2;
pub const TARGET_ES2022: u32 = 9;
pub const TARGET_ESNEXT: u32 = 99;

pub const MODULE_NONE: u32 = 0;
pub const MODULE_COMMONJS: u32 = 1;
pub const MODULE_ES2015: u32 = 5;
pub const MODULE_ES2020: u32 = 6;
pub const MODULE_ESNEXT: u32 = 99;
pub const MODULE_NODE16: u32 = 100;
pub const MODULE_NODENEXT: u32 = 199;
pub const MODULE_PRESERVE: u32 = 200;

pub const RESOLUTION_CLASSIC: u32 = 1;
pub const RESOLUTION_NODE10: u32 = 2;

pub const JSX_PRESERVE: u32 = 1;
pub const JSX_REACT: u32 = 2;
pub const JSX_REACT_NATIVE: u32 = 3;
pub const JSX_REACT_JSX: u32 = 4;
pub const JSX_REACT_JSXDEV: u32 = 5;

impl CompilerOptions {
    /// Sets an option from its name and value as text; `false` for a name this reads nothing from.
    pub fn set(&mut self, name: &str, value: &str) -> bool {
        let flag = value == "true";
        let number = value.parse::<u32>().ok();
        self.written.insert(name.to_string(), value.to_string());
        match name {
            "target" => self.target = number,
            "module" => self.module = number,
            "moduleResolution" => self.module_resolution = number,
            "moduleDetection" => self.module_detection = number,
            "jsx" => self.jsx = number,
            "jsxImportSource" => self.jsx_import_source = Some(value.to_string()),
            "jsxFactory" => self.jsx_factory = Some(value.to_string()),
            "jsxFragmentFactory" => self.jsx_fragment_factory = Some(value.to_string()),
            "reactNamespace" => self.react_namespace = Some(value.to_string()),
            "lib" => self.lib = Some(value.split(',').map(str::to_string).collect()),
            "strict" => self.strict = Some(flag),
            "noImplicitAny" => self.no_implicit_any = Some(flag),
            "noImplicitThis" => self.no_implicit_this = Some(flag),
            "strictNullChecks" => self.strict_null_checks = Some(flag),
            "strictFunctionTypes" => self.strict_function_types = Some(flag),
            "strictBindCallApply" => self.strict_bind_call_apply = Some(flag),
            "strictPropertyInitialization" => self.strict_property_initialization = Some(flag),
            "alwaysStrict" => self.always_strict = Some(flag),
            "allowJs" => self.allow_js = Some(flag),
            "checkJs" => self.check_js = Some(flag),
            "noLib" => self.no_lib = flag,
            "noResolve" => self.no_resolve = flag,
            "experimentalDecorators" => self.experimental_decorators = flag,
            "emitDecoratorMetadata" => self.emit_decorator_metadata = flag,
            "esModuleInterop" => self.es_module_interop = Some(flag),
            "allowSyntheticDefaultImports" => self.allow_synthetic_default_imports = Some(flag),
            "isolatedModules" => self.isolated_modules = flag,
            "noEmit" => self.no_emit = flag,
            "useDefineForClassFields" => self.use_define_for_class_fields = Some(flag),
            "exactOptionalPropertyTypes" => self.exact_optional_property_types = flag,
            "noUncheckedIndexedAccess" => self.no_unchecked_indexed_access = flag,
            "noImplicitReturns" => self.no_implicit_returns = flag,
            "erasableSyntaxOnly" => self.erasable_syntax_only = flag,
            "noImplicitOverride" => self.no_implicit_override = flag,
            "noErrorTruncation" => self.no_error_truncation = flag,
            "noUnusedLocals" => self.no_unused_locals = flag,
            "noUnusedParameters" => self.no_unused_parameters = flag,
            "noFallthroughCasesInSwitch" => self.no_fallthrough_cases_in_switch = flag,
            "noPropertyAccessFromIndexSignature" => self.no_property_access_from_index_signature = flag,
            "skipLibCheck" => self.skip_lib_check = flag,
            "types" => self.types = Some(value.split(',').filter(|v| !v.is_empty()).map(str::to_string).collect()),
            "strictBuiltinIteratorReturn" => self.strict_builtin_iterator_return = Some(flag),
            "useUnknownInCatchVariables" => self.use_unknown_in_catch_variables = Some(flag),
            "verbatimModuleSyntax" => self.verbatim_module_syntax = flag,
            "allowImportingTsExtensions" => self.allow_importing_ts_extensions = flag,
            "rewriteRelativeImportExtensions" => self.rewrite_relative_import_extensions = flag,
            "preserveConstEnums" => self.preserve_const_enums = flag,
            "allowNonTsExtensions" => self.allow_non_ts_extensions = flag,
            "allowUnreachableCode" => self.allow_unreachable_code = Some(flag),
            "allowUnusedLabels" => self.allow_unused_labels = Some(flag),
            "noUncheckedSideEffectImports" => self.no_unchecked_side_effect_imports = flag,
            "allowUmdGlobalAccess" => self.allow_umd_global_access = flag,
            "resolveJsonModule" => self.resolve_json_module = Some(flag),
            "skipDefaultLibCheck" => self.skip_default_lib_check = flag,
            "maxNodeModuleJsDepth" => self.max_node_module_js_depth = number,
            "suppressExcessPropertyErrors" => self.suppress_excess_property_errors = flag,
            "suppressImplicitAnyIndexErrors" => self.suppress_implicit_any_index_errors = flag,
            "noStrictGenericChecks" => self.no_strict_generic_checks = flag,
            "downlevelIteration" => self.downlevel_iteration = flag,
            "importHelpers" => self.import_helpers = flag,
            _ => return VERIFIED_ONLY.contains(&name),
        }
        true
    }

    /// An option as written, when it is one JavaScript takes as true.
    pub fn text(&self, name: &str) -> Option<&str> {
        self.written.get(name).map(String::as_str).filter(|v| !matches!(*v, "" | "false" | "0"))
    }

    pub fn is_set(&self, name: &str) -> bool {
        self.text(name).is_some()
    }

    /// Whether an option is set to `false`, rather than left unset.
    pub fn is_false(&self, name: &str) -> bool {
        self.written.get(name).is_some_and(|v| v == "false")
    }

    fn strict_value(&self, value: Option<bool>) -> bool {
        value.unwrap_or(self.strict.unwrap_or(false))
    }

    pub fn emit_script_target(&self) -> u32 {
        match self.target.filter(|&t| t != TARGET_ES3) {
            Some(target) => target,
            None => match self.module {
                Some(100 | 101) => 9,
                Some(102) => 10,
                Some(199) => 99,
                _ => 1,
            },
        }
    }

    pub fn emit_module_kind(&self) -> u32 {
        self.module.unwrap_or(if self.emit_script_target() >= TARGET_ES2015 { MODULE_ES2015 } else { MODULE_COMMONJS })
    }

    pub fn emit_module_resolution_kind(&self) -> u32 {
        self.module_resolution.unwrap_or(match self.emit_module_kind() {
            MODULE_COMMONJS => RESOLUTION_NODE10,
            100..=102 => 3,
            199 => 99,
            200 => 100,
            _ => RESOLUTION_CLASSIC,
        })
    }

    pub fn emit_module_detection_kind(&self) -> u32 {
        self.module_detection.unwrap_or(if (100..=199).contains(&self.emit_module_kind()) { 3 } else { 2 })
    }

    pub fn isolated_modules(&self) -> bool {
        self.isolated_modules || self.verbatim_module_syntax
    }

    pub fn es_module_interop(&self) -> bool {
        self.es_module_interop.unwrap_or(matches!(self.emit_module_kind(), 100..=102 | 199 | 200))
    }

    pub fn allow_synthetic_default_imports(&self) -> bool {
        self.allow_synthetic_default_imports.unwrap_or(
            self.es_module_interop() || self.emit_module_kind() == 4 || self.emit_module_resolution_kind() == 100,
        )
    }

    pub fn resolve_json_module(&self) -> bool {
        self.resolve_json_module
            .unwrap_or_else(|| matches!(self.emit_module_kind(), 102 | 199) || self.emit_module_resolution_kind() == 100)
    }

    pub fn allow_js(&self) -> bool {
        self.allow_js.unwrap_or(self.check_js.unwrap_or(false))
    }

    pub fn preserve_const_enums(&self) -> bool {
        self.preserve_const_enums || self.isolated_modules()
    }

    pub fn use_define_for_class_fields(&self) -> bool {
        self.use_define_for_class_fields.unwrap_or(self.emit_script_target() >= TARGET_ES2022)
    }

    pub fn emit_standard_class_fields(&self) -> bool {
        self.use_define_for_class_fields != Some(false) && self.emit_script_target() >= TARGET_ES2022
    }

    pub fn strict_null_checks(&self) -> bool {
        self.strict_value(self.strict_null_checks)
    }
    pub fn strict_function_types(&self) -> bool {
        self.strict_value(self.strict_function_types)
    }
    pub fn strict_bind_call_apply(&self) -> bool {
        self.strict_value(self.strict_bind_call_apply)
    }
    pub fn strict_property_initialization(&self) -> bool {
        self.strict_value(self.strict_property_initialization)
    }
    pub fn strict_builtin_iterator_return(&self) -> bool {
        self.strict_value(self.strict_builtin_iterator_return)
    }
    pub fn no_implicit_any(&self) -> bool {
        self.strict_value(self.no_implicit_any)
    }
    pub fn no_implicit_this(&self) -> bool {
        self.strict_value(self.no_implicit_this)
    }
    pub fn use_unknown_in_catch_variables(&self) -> bool {
        self.strict_value(self.use_unknown_in_catch_variables)
    }
    pub fn always_strict(&self) -> bool {
        self.strict_value(self.always_strict)
    }
}
