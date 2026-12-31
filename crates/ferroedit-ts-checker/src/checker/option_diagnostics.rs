//! `getCompilerOptionsDiagnostics`: `verifyCompilerOptions` and what else belongs to no file.
//!
//! A language service has no `tsconfig.json`, so every option error is one of no file.

use ferroedit_ts_syntax::diagnostic::Message;
use ferroedit_ts_syntax::diagnostics as d;
use serde_json::Value;

use super::Checker;
use crate::diagnostics::{Diagnostic, MessageChain};
use crate::options::{self, CompilerOptions};
use crate::program::{normalize_path, Program};

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// The names of the files `outDir` would be asked to keep the layout of.
pub(crate) fn emitted_files(program: &Program) -> Vec<&str> {
    let o = &program.options;
    program
        .files
        .iter()
        .filter(|f| !f.tree.is_declaration_file && !f.is_default_lib && !f.file_name.contains("/node_modules/"))
        // JSON is only written somewhere else than where it is.
        .filter(|f| !f.file_name.ends_with(".json") || o.text("outDir").is_some() || o.text("outFile").is_some())
        .map(|f| f.file_name.as_str())
        .collect()
}

/// `getCommonSourceDirectory`
pub(crate) fn source_directory(program: &Program) -> String {
    if let Some(root) = program.options.text("rootDir") {
        let root = normalize_path(root);
        return if root.ends_with('/') { root } else { format!("{root}/") };
    }
    let mut common: Option<Vec<&str>> = None;
    for name in emitted_files(program) {
        let mut parts: Vec<&str> = name.split('/').collect();
        parts.pop();
        common = Some(match common {
            None => parts,
            Some(mut common) => {
                let same = common.iter().zip(&parts).take_while(|(a, b)| a == b).count();
                common.truncate(same);
                common
            }
        });
    }
    common.map_or_else(String::new, |parts| parts.iter().map(|p| format!("{p}/")).collect())
}

struct Options<'a> {
    program: &'a Program,
    out: Vec<Diagnostic>,
}

impl Options<'_> {
    fn chain(&mut self, chain: MessageChain) {
        self.out.push(Diagnostic::new(None, 0, 0, chain));
    }

    fn report(&mut self, message: Message, args: &[&str]) {
        let args: Vec<Vec<u16>> = args.iter().map(|a| utf16(a)).collect();
        let args: Vec<&[u16]> = args.iter().map(Vec::as_slice).collect();
        self.chain(MessageChain::new(message, &args));
    }

    fn verify(&mut self) {
        let program = self.program;
        let o: &CompilerOptions = &program.options;
        let without = d::Option_0_cannot_be_specified_without_specifying_option_1;
        let with = d::Option_0_cannot_be_specified_with_option_1;
        let without_either = d::Option_0_cannot_be_specified_without_specifying_option_1_or_option_2;
        let strict_null = o.strict_null_checks.unwrap_or(o.strict.unwrap_or(false));
        if o.strict_property_initialization == Some(true) && !strict_null {
            self.report(without, &["strictPropertyInitialization", "strictNullChecks"]);
        }
        if o.exact_optional_property_types && !strict_null {
            self.report(without, &["exactOptionalPropertyTypes", "strictNullChecks"]);
        }
        let out_file = o.text("outFile").is_some();
        let isolated = o.isolated_modules || o.verbatim_module_syntax;
        let isolated_name = if o.verbatim_module_syntax { "verbatimModuleSyntax" } else { "isolatedModules" };
        if isolated && out_file {
            self.report(with, &["outFile", isolated_name]);
        }
        let declarations = o.is_set("declaration") || o.is_set("composite");
        if o.is_set("isolatedDeclarations") {
            if o.allow_js() {
                self.report(with, &["allowJs", "isolatedDeclarations"]);
            }
            if !declarations {
                self.report(without_either, &["isolatedDeclarations", "declaration", "composite"]);
            }
        }
        if o.is_set("inlineSourceMap") {
            if o.is_set("sourceMap") {
                self.report(with, &["sourceMap", "inlineSourceMap"]);
            }
            if o.is_set("mapRoot") {
                self.report(with, &["mapRoot", "inlineSourceMap"]);
            }
        }
        if o.is_set("composite") {
            if o.is_false("declaration") {
                self.report(d::Composite_projects_may_not_disable_declaration_emit, &["declaration"]);
            }
            if o.is_false("incremental") {
                self.report(d::Composite_projects_may_not_disable_incremental_compilation, &["declaration"]);
            }
        }
        if o.text("tsBuildInfoFile").is_none() && o.is_set("incremental") && !out_file {
            self.report(d::Option_incremental_can_only_be_specified_using_tsconfig_emitting_to_single_file_or_when_option_tsBuildInfoFile_is_specified, &[]);
        }
        self.deprecated();
        self.paths();
        if !o.is_set("sourceMap") && !o.is_set("inlineSourceMap") {
            let message = d::Option_0_can_only_be_used_when_either_option_inlineSourceMap_or_option_sourceMap_is_provided;
            if o.is_set("inlineSources") {
                self.report(message, &["inlineSources"]);
            }
            if o.text("sourceRoot").is_some() {
                self.report(message, &["sourceRoot"]);
            }
        }
        if o.text("mapRoot").is_some() && !(o.is_set("sourceMap") || o.is_set("declarationMap")) {
            self.report(without_either, &["mapRoot", "sourceMap", "declarationMap"]);
        }
        if o.text("declarationDir").is_some() {
            if !declarations {
                self.report(without_either, &["declarationDir", "declaration", "composite"]);
            }
            if out_file {
                self.report(with, &["declarationDir", "outFile"]);
            }
        }
        if o.is_set("declarationMap") && !declarations {
            self.report(without_either, &["declarationMap", "declaration", "composite"]);
        }
        if o.lib.is_some() && o.no_lib {
            self.report(with, &["lib", "noLib"]);
        }
        let target = o.emit_script_target();
        // `--outFile` with a module but `module` unset is a file's error.
        if isolated {
            if o.module == Some(options::MODULE_NONE) && target < options::TARGET_ES2015 && o.isolated_modules {
                self.report(
                    d::Option_isolatedModules_can_only_be_used_when_either_option_module_is_provided_or_option_target_is_ES2015_or_higher,
                    &["isolatedModules", "target"],
                );
            }
            if o.is_false("preserveConstEnums") {
                self.report(d::Option_preserveConstEnums_cannot_be_disabled_when_0_is_enabled, &[isolated_name, "preserveConstEnums"]);
            }
        }
        if out_file && !o.is_set("emitDeclarationOnly") && o.module.is_some_and(|m| m != options::MODULE_NONE && m != 2 && m != 4) {
            self.report(d::Only_amd_and_system_modules_are_supported_alongside_0, &["outFile", "module"]);
        }
        let module = o.emit_module_kind();
        let resolution = o.emit_module_resolution_kind();
        if o.resolve_json_module() {
            if resolution == options::RESOLUTION_CLASSIC {
                self.report(d::Option_resolveJsonModule_cannot_be_specified_when_moduleResolution_is_set_to_classic, &["resolveJsonModule"]);
            } else if matches!(module, 0 | 3 | 4) {
                self.report(d::Option_resolveJsonModule_cannot_be_specified_when_module_is_set_to_none_system_or_umd, &["resolveJsonModule", "module"]);
            }
        }
        self.common_directory();
        if o.check_js == Some(true) && !o.allow_js() {
            self.report(without, &["checkJs", "allowJs"]);
        }
        if o.is_set("emitDeclarationOnly") && !declarations {
            self.report(without_either, &["emitDeclarationOnly", "declaration", "composite"]);
        }
        if o.emit_decorator_metadata && !o.experimental_decorators {
            self.report(without, &["emitDecoratorMetadata", "experimentalDecorators"]);
        }
        let jsx_name = match o.jsx {
            Some(2) => "react",
            Some(4) => "react-jsx",
            Some(5) => "react-jsxdev",
            _ => "",
        };
        let automatic = matches!(o.jsx, Some(4 | 5));
        let jsx_conflict = d::Option_0_cannot_be_specified_when_option_jsx_is_1;
        let factory = o.jsx_factory.as_deref().filter(|f| !f.is_empty());
        let namespace = o.react_namespace.as_deref().filter(|n| !n.is_empty());
        let identifier = |text: &str| ferroedit_ts_syntax::chars::is_identifier_text(&utf16(text), target);
        // `parseIsolatedEntityName`
        let entity_name = |text: &str| text.split('.').all(|part| identifier(part.trim()));
        if let Some(factory) = factory {
            if namespace.is_some() {
                self.report(with, &["reactNamespace", "jsxFactory"]);
            }
            if automatic {
                self.report(jsx_conflict, &["jsxFactory", jsx_name]);
            }
            if !entity_name(factory) {
                self.report(d::Invalid_value_for_jsxFactory_0_is_not_a_valid_identifier_or_qualified_name, &[factory]);
            }
        } else if let Some(namespace) = namespace.filter(|n| !identifier(n)) {
            self.report(d::Invalid_value_for_reactNamespace_0_is_not_a_valid_identifier, &[namespace]);
        }
        if let Some(fragment) = o.jsx_fragment_factory.as_deref().filter(|f| !f.is_empty()) {
            if factory.is_none() {
                self.report(without, &["jsxFragmentFactory", "jsxFactory"]);
            }
            if automatic {
                self.report(jsx_conflict, &["jsxFragmentFactory", jsx_name]);
            }
            if !entity_name(fragment) {
                self.report(d::Invalid_value_for_jsxFragmentFactory_0_is_not_a_valid_identifier_or_qualified_name, &[fragment]);
            }
        }
        if namespace.is_some() && automatic {
            self.report(jsx_conflict, &["reactNamespace", jsx_name]);
        }
        if o.jsx_import_source.as_deref().is_some_and(|s| !s.is_empty()) && o.jsx == Some(options::JSX_REACT) {
            self.report(jsx_conflict, &["jsxImportSource", jsx_name]);
        }
        if o.verbatim_module_syntax && matches!(module, 2..=4) {
            self.report(d::Option_verbatimModuleSyntax_cannot_be_used_when_module_is_set_to_UMD_AMD_or_System, &["verbatimModuleSyntax"]);
        }
        if o.allow_importing_ts_extensions && !(o.no_emit || o.is_set("emitDeclarationOnly") || o.rewrite_relative_import_extensions) {
            self.report(d::Option_allowImportingTsExtensions_can_only_be_used_when_either_noEmit_or_emitDeclarationOnly_is_set, &[]);
        }
        let exports = (3..=100).contains(&resolution);
        for name in ["resolvePackageJsonExports", "resolvePackageJsonImports", "customConditions"] {
            // A list is true even when it is empty.
            let set = if name == "customConditions" { o.written.contains_key(name) } else { o.is_set(name) };
            if set && !exports {
                self.report(d::Option_0_can_only_be_used_when_moduleResolution_is_set_to_node16_nodenext_or_bundler, &[name]);
            }
        }
        if resolution == 100 && !(5..=99).contains(&module) && module != options::MODULE_PRESERVE {
            self.report(d::Option_0_can_only_be_used_when_module_is_set_to_preserve_or_to_es2015_or_later, &["bundler"]);
        }
        if (100..=199).contains(&module) && !(3..=99).contains(&resolution) {
            let (kind, resolution_name) = match module {
                101 => ("Node18", "Node16"),
                102 => ("Node20", "Node16"),
                199 => ("NodeNext", "NodeNext"),
                _ => ("Node16", "Node16"),
            };
            self.report(d::Option_moduleResolution_must_be_set_to_0_or_left_unspecified_when_option_module_is_set_to_1, &[resolution_name, kind]);
        } else if (3..=99).contains(&resolution) && !(100..=199).contains(&module) {
            let name = if resolution == 99 { "NodeNext" } else { "Node16" };
            self.report(d::Option_module_must_be_set_to_0_when_option_moduleResolution_is_set_to_1, &[name, name]);
        }
        if !o.no_emit && !o.is_set("suppressOutputPathCheck") {
            self.output_paths();
        }
    }

    /// `verifyDeprecatedCompilerOptions`: all of them are removed by this version.
    fn deprecated(&mut self) {
        let program = self.program;
        let o = &program.options;
        if o.text("ignoreDeprecations").is_some_and(|v| v != "5.0") {
            self.report(d::Invalid_value_for_ignoreDeprecations, &[]);
        }
        if o.target == Some(options::TARGET_ES3) {
            self.report(d::Option_0_1_has_been_removed_Please_remove_it_from_your_configuration, &["target", "ES3"]);
        }
        let removed = [
            ("noImplicitUseStrict", None),
            ("keyofStringsOnly", None),
            ("suppressExcessPropertyErrors", None),
            ("suppressImplicitAnyIndexErrors", None),
            ("noStrictGenericChecks", None),
            ("charset", None),
            ("out", Some("outFile")),
            ("importsNotUsedAsValues", Some("verbatimModuleSyntax")),
            ("preserveValueImports", Some("verbatimModuleSyntax")),
        ];
        for (name, instead) in removed {
            if !o.is_set(name) {
                continue;
            }
            let written = utf16(name);
            let mut chain = MessageChain::new(d::Option_0_has_been_removed_Please_remove_it_from_your_configuration, &[&written]);
            if let Some(instead) = instead {
                chain.next = vec![MessageChain::new(d::Use_0_instead, &[&utf16(instead)])];
            }
            self.chain(chain);
        }
    }

    fn paths(&mut self) {
        let program = self.program;
        let o = &program.options;
        let Some(Value::Object(paths)) = o.text("paths").and_then(|t| serde_json::from_str(t).ok()) else { return };
        let one_asterisk = |s: &str| s.matches('*').count() <= 1;
        let has_base = o.text("baseUrl").is_some();
        for (key, value) in &paths {
            if !one_asterisk(key) {
                self.report(d::Pattern_0_can_have_at_most_one_Asterisk_character, &[key]);
            }
            let Value::Array(list) = value else {
                self.report(d::Substitutions_for_pattern_0_should_be_an_array, &[key]);
                continue;
            };
            if list.is_empty() {
                self.report(d::Substitutions_for_pattern_0_shouldn_t_be_an_empty_array, &[key]);
            }
            for substitution in list {
                let Value::String(text) = substitution else {
                    let kind = match substitution {
                        Value::Number(_) => "number",
                        Value::Bool(_) => "boolean",
                        _ => "object",
                    };
                    self.report(d::Substitution_0_for_pattern_1_has_incorrect_type_expected_string_got_2, &[&substitution.to_string(), key, kind]);
                    continue;
                };
                if !one_asterisk(text) {
                    self.report(d::Substitution_0_in_pattern_1_can_have_at_most_one_Asterisk_character, &[text, key]);
                }
                let relative = matches!(text.as_str(), "." | "..")
                    || ["./", "../", ".\\", "..\\"].iter().any(|p| text.starts_with(p));
                let absolute = text.starts_with('/') || text.starts_with('\\') || text.contains("://") || text.as_bytes().get(1) == Some(&b':');
                if !has_base && !relative && !absolute {
                    self.report(d::Non_relative_paths_are_not_allowed_when_baseUrl_is_not_set_Did_you_forget_a_leading_Slash, &[]);
                }
            }
        }
    }

    fn common_directory(&mut self) {
        let o = &self.program.options;
        if o.text("outDir").is_some() && source_directory(self.program).is_empty() && emitted_files(self.program).iter().any(|f| f.contains('/')) {
            self.report(d::Cannot_find_the_common_subdirectory_path_for_the_input_files, &["outDir"]);
        }
    }

    /// `verifyEmitFilePath` for every file that would be written.
    fn output_paths(&mut self) {
        let program = self.program;
        let o = &program.options;
        let declarations = o.is_set("declaration") || o.is_set("composite");
        let strip = |name: &str| {
            [".d.ts", ".d.mts", ".d.cts", ".tsx", ".ts", ".jsx", ".js", ".mts", ".mjs", ".cts", ".cjs", ".json"]
                .iter()
                .find_map(|e| name.strip_suffix(e))
                .unwrap_or(name)
                .to_string()
        };
        let directory = if o.text("outDir").is_some() || o.text("declarationDir").is_some() { source_directory(self.program) } else { String::new() };
        let place = |name: &str, out: Option<&str>| match out {
            Some(out) => {
                let relative = name.strip_prefix(&directory).unwrap_or(name);
                crate::program::normalize_path(&format!("{}/{relative}", out.trim_end_matches('/')))
            }
            None => name.to_string(),
        };
        let mut outputs: Vec<(String, String)> = Vec::new();
        if let Some(out_file) = o.text("outFile") {
            if !emitted_files(self.program).is_empty() {
                outputs.push((out_file.to_string(), format!("{}.d.ts", strip(out_file))));
            }
        } else {
            for name in emitted_files(self.program) {
                let extension = if name.ends_with(".json") {
                    ".json"
                } else if o.jsx == Some(options::JSX_PRESERVE) && (name.ends_with(".jsx") || name.ends_with(".tsx")) {
                    ".jsx"
                } else if name.ends_with(".mts") || name.ends_with(".mjs") {
                    ".mjs"
                } else if name.ends_with(".cts") || name.ends_with(".cjs") {
                    ".cjs"
                } else {
                    ".js"
                };
                let script = format!("{}{extension}", strip(&place(name, o.text("outDir"))));
                // JSON written where it is, is not written.
                let script = if name.ends_with(".json") && script == name { String::new() } else { script };
                let declaration = if name.ends_with(".json") {
                    String::new()
                } else {
                    let suffix = match extension {
                        ".mjs" => ".d.mts",
                        ".cjs" => ".d.cts",
                        _ => ".d.ts",
                    };
                    format!("{}{suffix}", strip(&place(name, o.text("declarationDir").or(o.text("outDir")))))
                };
                outputs.push((script, declaration));
            }
        }
        let mut seen = std::collections::HashSet::new();
        for (script, declaration) in outputs {
            let script = if o.is_set("emitDeclarationOnly") { String::new() } else { script };
            let declaration = if declarations { declaration } else { String::new() };
            for path in [script, declaration] {
                if path.is_empty() {
                    continue;
                }
                let written = utf16(&path);
                if program.file_index(&path).is_some() {
                    let mut chain = MessageChain::new(d::Cannot_write_file_0_because_it_would_overwrite_input_file, &[&written]);
                    chain.next = vec![MessageChain::new(
                        d::Adding_a_tsconfig_json_file_will_help_organize_projects_that_contain_both_TypeScript_and_JavaScript_files_Learn_more_at_https_Colon_Slash_Slashaka_ms_Slashtsconfig,
                        &[],
                    )];
                    self.chain(chain);
                }
                if !seen.insert(path) {
                    self.report(d::Cannot_write_file_0_because_it_would_be_overwritten_by_multiple_input_files, &[&String::from_utf16_lossy(&written)]);
                }
            }
        }
    }
}

impl<'p> Checker<'p> {
    /// What `verifyCompilerOptions` reports at the first module file of the program.
    pub(crate) fn module_option_errors(&mut self, file: usize) -> Vec<Diagnostic> {
        let program = self.program;
        let o = &program.options;
        let first = program.files.iter().position(|f| !f.tree.is_declaration_file && f.tree.external_module_indicator != 0);
        if first != Some(file) {
            return Vec::new();
        }
        let indicator = program.files[file].tree.external_module_indicator;
        let node = crate::checker::Node { file: file as u32, id: indicator };
        let mut out = Vec::new();
        let isolated = o.isolated_modules || o.verbatim_module_syntax;
        if !isolated && o.emit_script_target() < options::TARGET_ES2015 && o.module == Some(options::MODULE_NONE) {
            out.push(self.diagnostic_for_node(node, d::Cannot_use_imports_exports_or_module_augmentations_when_module_is_none, &[]));
        }
        if o.text("outFile").is_some() && !o.is_set("emitDeclarationOnly") && o.module.is_none() {
            let name = utf16("outFile");
            out.push(self.diagnostic_for_node(node, d::Cannot_compile_modules_using_option_0_unless_the_module_flag_is_amd_or_system, &[&name]));
        }
        out
    }

    /// The option diagnostics and the global ones, each sorted and without repeats.
    pub fn compiler_options_diagnostics(&mut self, root_names: &[String]) -> Vec<Diagnostic> {
        let mut options = Options { program: self.program, out: self.program.global_errors.clone() };
        options.verify();
        let mut list = sort(options.out);
        if !root_names.is_empty() {
            list.extend(sort(self.diagnostics.iter().filter(|d| d.file.is_none()).cloned().collect()));
        }
        list
    }
}

/// `sortAndDeduplicateDiagnostics` of diagnostics of no file.
fn sort(mut list: Vec<Diagnostic>) -> Vec<Diagnostic> {
    fn text(chain: &MessageChain, out: &mut Vec<Vec<u16>>) {
        out.push(chain.text.clone());
        for next in &chain.next {
            text(next, out);
        }
    }
    let key = |d: &Diagnostic| {
        let mut out = Vec::new();
        text(&d.message, &mut out);
        (d.message.code, out)
    };
    list.sort_by_key(key);
    list.dedup_by(|a, b| key(a) == key(b));
    list
}
