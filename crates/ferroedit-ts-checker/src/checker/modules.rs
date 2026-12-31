//! Modules and aliases: finding the module a specifier names, what an import or export stands for,
//! and the checks of import and export declarations.

use ferroedit_ts_syntax::ast::flags as node_flags;
use ferroedit_ts_syntax::ast::Atom;
use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::data::*;
use super::declared::utf16;
use super::Checker;
use crate::generated::flags::modifier_flags as mf;
use crate::generated::flags::symbol_flags as sf;

const ALL_MEANINGS: u32 = sf::VALUE | sf::TYPE | sf::NAMESPACE;

/// What `export *` statements say about which names are type-only.
#[derive(Default)]
struct ExportStarNames {
    type_only: ferroedit_ts_syntax::hash::HashMap<Atom, Node>,
    values: ferroedit_ts_syntax::hash::HashSet<Atom>,
}

impl<'p> Checker<'p> {
    // Finding modules.

    pub(crate) fn resolve_external_module_name(&mut self, location: Node, specifier: Node, ignore_errors: bool) -> SymbolId {
        if !matches!(self.kind(specifier), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL) {
            return 0;
        }
        let reference = self.text_u16(specifier).to_vec();
        let classic = self.program.options.emit_module_resolution_kind() == 1;
        let message = if classic {
            d::Cannot_find_module_0_Did_you_mean_to_set_the_moduleResolution_option_to_nodenext_or_to_add_aliases_to_the_paths_option
        } else {
            d::Cannot_find_module_0_or_its_corresponding_type_declarations
        };
        let error_node = if ignore_errors { Node::NONE } else { specifier };
        self.resolve_external_module(location, &reference, message, error_node)
    }

    pub(crate) fn resolve_external_module(&mut self, location: Node, reference: &[u16], not_found: ferroedit_ts_syntax::diagnostic::Message, error_node: Node) -> SymbolId {
        let text = String::from_utf16_lossy(reference);
        if error_node.is_some() && text.starts_with("@types/") {
            let trimmed = utf16(&text["@types/".len()..]);
            self.error(error_node, d::Cannot_import_type_declaration_files_Consider_importing_0_instead_of_1, &[&trimmed, reference]);
        }
        if !crate::program::is_external_module_name_relative(reference) {
            let name = self.atom(&format!("\"{text}\""));
            let globals = self.globals;
            let ambient = self.get_symbol(globals, name, sf::VALUE_MODULE);
            if ambient != 0 {
                return self.get_merged_symbol(ambient);
            }
        }
        let source = &self.program.files[location.file as usize];
        let resolved = source.resolutions.get(&text).cloned();
        let target = source.resolved_imports.get(&text).copied();
        let diagnostic = resolved.as_ref().filter(|_| error_node.is_some()).and_then(|r| self.resolution_diagnostic(r));
        let jsx_not_set = |m: &Option<ferroedit_ts_syntax::diagnostic::Message>| m.is_some_and(|m| m.code == d::Module_0_was_resolved_to_1_but_jsx_is_not_set.code);
        let found = match &resolved {
            Some(r) if diagnostic.is_none() || jsx_not_set(&diagnostic) => target.map(|t| (r, t)),
            _ => None,
        };
        if let Some((resolved, target)) = found {
            let file_name = utf16(&resolved.file_name);
            if let Some(diagnostic) = diagnostic {
                self.error(error_node, diagnostic, &[reference, &file_name]);
            }
            if error_node.is_some() {
                self.check_extension_in_specifier(location, resolved, &text, error_node);
            }
            let root = self.source_file_node(target as u32);
            if self.is_external_or_common_js_module(target as u32) {
                let symbol = self.node_symbol(root);
                if error_node.is_some() && resolved.is_external_library() && !resolved.is_ts_or_json() {
                    self.error_on_implicit_any_module(false, error_node, resolved, reference);
                }
                if error_node.is_some() && matches!(self.program.options.emit_module_kind(), 100 | 101) {
                    self.check_require_of_module(location, target, reference, error_node);
                }
                return self.get_merged_symbol(symbol);
            }
            if error_node.is_some() && !self.is_side_effect_import(error_node) {
                let name = utf16(&self.program.files[target].file_name);
                self.error(error_node, d::File_0_is_not_a_module, &[&name]);
            }
            return 0;
        }
        if let Some(pattern) = self.best_pattern_ambient_module(reference) {
            return self.get_merged_symbol(pattern);
        }
        if error_node.is_none() {
            return 0;
        }
        if let Some(resolved) = &resolved {
            let untyped = diagnostic.map_or(!resolved.is_ts_or_json(), |m| m.code == d::Could_not_find_a_declaration_file_for_module_0_1_implicitly_has_an_any_type.code);
            if untyped {
                let augmentation = self.kind(self.parent(error_node)) == k::MODULE_DECLARATION;
                if augmentation {
                    let file_name = utf16(&resolved.file_name);
                    self.error(error_node, d::Invalid_module_name_in_augmentation_Module_0_resolves_to_an_untyped_module_at_1_which_cannot_be_augmented, &[reference, &file_name]);
                } else {
                    let is_error = self.program.options.no_implicit_any();
                    self.error_on_implicit_any_module(is_error, error_node, resolved, reference);
                }
                return 0;
            }
        }
        if let (Some(diagnostic), Some(resolved)) = (diagnostic, &resolved) {
            let file_name = utf16(&resolved.file_name);
            self.error(error_node, diagnostic, &[reference, &file_name]);
            return 0;
        }
        let resolution_kind = self.program.options.emit_module_resolution_kind();
        if text.ends_with(".json") && !self.program.options.resolve_json_module() && resolution_kind != 1 && !matches!(self.program.options.emit_module_kind(), 0 | 2 | 3 | 4) {
            self.error(error_node, d::Cannot_find_module_0_Consider_using_resolveJsonModule_to_import_module_with_json_extension, &[reference]);
        } else {
            self.error(error_node, not_found, &[reference]);
        }
        0
    }

    /// `getEmitModuleFormatOfFile`
    pub(crate) fn emit_module_format(&self, file: u32) -> u32 {
        match self.program.files[file as usize].implied_format {
            0 => self.program.options.emit_module_kind(),
            format => format,
        }
    }

    /// `getEmitSyntaxForUsageLocation`: 1 for `require`, 99 for `import`, 0 where neither.
    pub(crate) fn emit_syntax_for(&self, specifier: Node) -> u32 {
        let parent = self.parent(specifier);
        if self.kind(parent) == k::EXTERNAL_MODULE_REFERENCE || self.is_require_call(parent, false) {
            return 1;
        }
        let kind = self.program.options.emit_module_kind();
        let format = self.emit_module_format(specifier.file);
        if self.kind(parent) == k::CALL_EXPRESSION && self.kind(self.expression(parent)) == k::IMPORT_KEYWORD {
            return if !matches!(kind, 100..=200) && format < 5 { 1 } else { 99 };
        }
        match format {
            1 => 1,
            5..=99 | 200 => 99,
            _ => 0,
        }
    }

    /// `isOnlyImportableAsDefault`: a JSON file imported by an ECMAScript module under Node.
    fn is_only_importable_as_default(&mut self, usage: Node) -> bool {
        if !matches!(self.program.options.emit_module_kind(), 100..=199) || self.emit_syntax_for(usage) != 99 {
            return false;
        }
        let module = self.resolve_external_module_name(usage, usage, true);
        if module == 0 {
            return false;
        }
        let file = self.source_file_of_module(module);
        file.is_some() && {
            // The worker reads a `.json` file as whatever its settings say scripts are.
            self.tree(file).script_kind == 6 || self.program.files[file.file as usize].file_name.ends_with(".d.json.ts")
        }
    }

    /// `createDefaultPropertyWrapperForModule`
    fn default_property_wrapper(&mut self, symbol: SymbolId, original: SymbolId, anonymous: SymbolId) -> TypeId {
        let members = self.create_symbol_table();
        let name = self.atom("default");
        let property = self.create_symbol(sf::ALIAS, name);
        self.sym(property).parent = original;
        let literal = self.get_string_literal_type(name);
        self.links_mut(property).name_type = Some(literal);
        let target = self.resolve_symbol(symbol);
        self.links_mut(property).alias_target = target;
        self.table_set(members, name, property);
        self.create_anonymous_type(anonymous, members, Default::default(), Default::default(), Default::default())
    }

    /// The type `import()` promises: `getTypeWithSyntheticDefaultOnly`, else the
    /// `getTypeWithSyntheticDefaultImportType` view.
    pub(crate) fn dynamic_import_type(&mut self, t: TypeId, symbol: SymbolId, module: SymbolId, specifier: Node) -> TypeId {
        if self.is_only_importable_as_default(specifier) && !self.is_error_type(t) {
            if let Some(&cached) = self.default_only_types.get(&t) {
                return cached;
            }
            let wrapper = self.default_property_wrapper(symbol, module, 0);
            self.default_only_types.insert(t, wrapper);
            return wrapper;
        }
        self.synthetic_default_type(t, symbol, module, specifier)
    }

    /// `getTypeWithSyntheticDefaultImportType`
    fn synthetic_default_type(&mut self, t: TypeId, symbol: SymbolId, original: SymbolId, specifier: Node) -> TypeId {
        if !self.program.options.allow_synthetic_default_imports() || self.is_error_type(t) {
            return t;
        }
        if let Some(&cached) = self.synthetic_default_types.get(&t) {
            return cached;
        }
        let file = self.source_file_of_module(original);
        let synthetic = if self.can_have_synthetic_default(file, original, false, specifier) {
            let name = self.atom("__type");
            let anonymous = self.create_symbol(sf::TYPE_LITERAL, name);
            let wrapper = self.default_property_wrapper(symbol, original, anonymous);
            self.links_mut(anonymous).type_ = Some(wrapper);
            if self.is_valid_spread_type(t) {
                self.get_spread_type(t, wrapper, anonymous, 0, false)
            } else {
                wrapper
            }
        } else {
            t
        };
        self.synthetic_default_types.insert(t, synthetic);
        synthetic
    }

    /// `cloneTypeAsModuleType`
    fn clone_type_as_module_type(&mut self, symbol: SymbolId, module_type: TypeId, import: Node) -> SymbolId {
        let (flags, name) = (self.symbol(symbol).flags, self.symbol(symbol).name);
        let result = self.create_symbol(flags, name);
        let source = self.symbol(symbol);
        let (declarations, parent, value, members, exports) = (source.declarations.clone(), source.parent, source.value_declaration, source.members, source.exports);
        self.sym(result).declarations = declarations;
        self.sym(result).parent = parent;
        self.sym(result).value_declaration = value;
        self.links_mut(result).target = symbol;
        self.links_mut(result).originating_import = import;
        if members != 0 {
            let copy = self.create_symbol_table();
            for (name, member) in self.table_entries(members) {
                self.table_set(copy, name, member);
            }
            self.sym(result).members = copy;
        }
        if exports != 0 {
            let copy = self.create_symbol_table();
            for (name, export) in self.table_entries(exports) {
                self.table_set(copy, name, export);
            }
            self.sym(result).exports = copy;
        }
        let resolved = self.resolve_structured_type_members(module_type);
        let t = self.create_anonymous_type(result, resolved.members, Default::default(), Default::default(), resolved.index_infos.clone());
        self.links_mut(result).type_ = Some(t);
        result
    }

    /// `getResolutionDiagnostic`: why a resolved file is not read.
    fn resolution_diagnostic(&self, resolved: &crate::resolution::Resolved) -> Option<ferroedit_ts_syntax::diagnostic::Message> {
        let options = &self.program.options;
        let jsx = options.jsx.is_none().then_some(d::Module_0_was_resolved_to_1_but_jsx_is_not_set);
        let js = (!options.allow_js() && options.no_implicit_any()).then_some(d::Could_not_find_a_declaration_file_for_module_0_1_implicitly_has_an_any_type);
        match resolved.extension.as_str() {
            ".tsx" => jsx,
            ".jsx" => jsx.or(js),
            ".js" | ".mjs" | ".cjs" => js,
            ".json" => (!options.resolve_json_module()).then_some(d::Module_0_was_resolved_to_1_but_resolveJsonModule_is_not_used),
            _ => None,
        }
    }

    /// What an import may say about a file's TypeScript extension.
    fn check_extension_in_specifier(&mut self, location: Node, resolved: &crate::resolution::Resolved, text: &str, error_node: Node) {
        if !resolved.using_ts_extension {
            return;
        }
        let declaration_file = text.ends_with(".d.ts") || text.ends_with(".d.mts") || text.ends_with(".d.cts");
        let options = &self.program.options;
        let allowed = options.allow_importing_ts_extensions || self.program.files[location.file as usize].tree.is_declaration_file;
        if !declaration_file && allowed {
            return;
        }
        let import = self.find_ancestor(location, |c, n| c.kind(n) == k::IMPORT_DECLARATION);
        let written = if import.is_some() && self.child(import, F::ImportClause).is_some() {
            self.child(import, F::ImportClause)
        } else {
            self.find_ancestor(location, |c, n| matches!(c.kind(n), k::IMPORT_EQUALS_DECLARATION | k::EXPORT_DECLARATION))
        };
        let type_only = written.is_some() && self.is_type_only_import_or_export(written);
        let import_call = self.find_ancestor(location, |c, n| c.kind(n) == k::CALL_EXPRESSION && c.kind(c.expression(n)) == k::IMPORT_KEYWORD).is_some();
        let extension = [".d.ts", ".d.mts", ".d.cts", ".ts", ".tsx", ".mts", ".cts"].into_iter().find(|e| text.ends_with(e)).unwrap_or(".ts");
        if declaration_file {
            if written.is_some() && !type_only || import_call {
                let stem = &text[..text.len() - extension.len()];
                let esm = matches!(self.program.options.emit_module_kind(), 5..=99 | 200);
                let suggested = if esm {
                    let script = if extension == ".d.mts" { ".mjs" } else if extension == ".d.cts" { ".cjs" } else { ".js" };
                    format!("{stem}{script}")
                } else {
                    stem.to_string()
                };
                self.error(error_node, d::A_declaration_file_cannot_be_imported_without_import_type_Did_you_mean_to_import_an_implementation_file_0_instead, &[&utf16(&suggested)]);
            }
            return;
        }
        let import_type = self.find_ancestor(location, |c, n| c.kind(n) == k::IMPORT_TYPE).is_some();
        if !type_only && !import_type {
            self.error(error_node, d::An_import_path_can_only_end_with_a_0_extension_when_allowImportingTsExtensions_is_enabled, &[&utf16(extension)]);
        }
    }

    /// `errorOnImplicitAnyModule`
    fn error_on_implicit_any_module(&mut self, is_error: bool, error_node: Node, resolved: &crate::resolution::Resolved, reference: &[u16]) {
        if self.is_side_effect_import(error_node) {
            return;
        }
        let file_name = utf16(&resolved.file_name);
        self.error_or_suggestion(is_error, error_node, d::Could_not_find_a_declaration_file_for_module_0_1_implicitly_has_an_any_type, &[reference, &file_name]);
    }

    /// The error for a CommonJS file's `require` of an ECMAScript module, under node16 and node18.
    fn check_require_of_module(&mut self, location: Node, target: usize, reference: &[u16], error_node: Node) {
        let esm = |name: &str| name.ends_with(".mts") || name.ends_with(".mjs") || name.ends_with(".d.mts");
        let current = &self.program.files[location.file as usize].file_name;
        let import_equals = self.find_ancestor(location, |c, n| c.kind(n) == k::IMPORT_EQUALS_DECLARATION).is_some();
        let import_call = self.find_ancestor(location, |c, n| c.kind(n) == k::CALL_EXPRESSION && c.kind(c.expression(n)) == k::IMPORT_KEYWORD).is_some();
        let sync = !esm(current) && !import_call || import_equals;
        if !sync || !esm(&self.program.files[target].file_name) {
            return;
        }
        let holder = self.find_ancestor(location, |c, n| matches!(c.kind(n), k::IMPORT_TYPE | k::EXPORT_DECLARATION | k::IMPORT_DECLARATION));
        if holder.is_some() && self.kind(holder) != k::IMPORT_TYPE && self.child(holder, F::Attributes).is_some() {
            return;
        }
        if import_equals {
            self.error(error_node, d::Module_0_cannot_be_imported_using_this_construct_The_specifier_only_resolves_to_an_ES_module_which_cannot_be_imported_with_require_Use_an_ECMAScript_import_instead, &[reference]);
        } else {
            let type_only = holder.is_some() && self.kind(holder) == k::IMPORT_DECLARATION && {
                let clause = self.child(holder, F::ImportClause);
                clause.is_some() && self.tree(clause).node(clause.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY != 0
            };
            let message = if type_only {
                d::Type_only_import_of_an_ECMAScript_module_from_a_CommonJS_module_must_have_a_resolution_mode_attribute
            } else if holder.is_some() && self.kind(holder) == k::IMPORT_TYPE {
                d::Type_import_of_an_ECMAScript_module_from_a_CommonJS_module_must_have_a_resolution_mode_attribute
            } else {
                d::The_current_file_is_a_CommonJS_module_whose_imports_will_produce_require_calls_however_the_referenced_file_is_an_ECMAScript_module_and_cannot_be_imported_with_require_Consider_writing_a_dynamic_import_0_call_instead
            };
            let detail = self.mode_mismatch_detail(location.file);
            let index = self.error(error_node, message, &[reference]);
            if let Some(detail) = detail {
                self.diagnostics[index].message.next.push(detail);
            }
        }
    }

    /// `createModeMismatchDetails`: how to make a file an ECMAScript module.
    fn mode_mismatch_detail(&self, file: u32) -> Option<crate::diagnostics::MessageChain> {
        use crate::diagnostics::MessageChain;
        let source = &self.program.files[file as usize];
        let name = &source.file_name;
        let target = if name.ends_with(".d.ts") || name.ends_with(".ts") {
            Some(".mts")
        } else if name.ends_with(".js") {
            Some(".mjs")
        } else if name.ends_with(".tsx") || name.ends_with(".jsx") {
            None
        } else {
            return None;
        };
        let target = target.map(utf16);
        Some(match (&source.package_scope, target) {
            (Some((directory, false)), target) => {
                let package = utf16(&format!("{}/package.json", directory.trim_end_matches('/')));
                match target {
                    Some(target) => MessageChain::new(d::To_convert_this_file_to_an_ECMAScript_module_change_its_file_extension_to_0_or_add_the_field_type_Colon_module_to_1, &[&target, &package]),
                    None => MessageChain::new(d::To_convert_this_file_to_an_ECMAScript_module_add_the_field_type_Colon_module_to_0, &[&package]),
                }
            }
            (_, Some(target)) => MessageChain::new(d::To_convert_this_file_to_an_ECMAScript_module_change_its_file_extension_to_0_or_create_a_local_package_json_file_with_type_Colon_module, &[&target]),
            (_, None) => MessageChain::new(d::To_convert_this_file_to_an_ECMAScript_module_create_a_local_package_json_file_with_type_Colon_module, &[]),
        })
    }

    /// The `declare module` with a `*` that best matches a specifier.
    fn best_pattern_ambient_module(&mut self, reference: &[u16]) -> Option<SymbolId> {
        let globals = self.globals;
        let mut best: Option<(usize, SymbolId)> = None;
        for (name, symbol) in self.table_entries(globals) {
            if self.symbol(symbol).flags & sf::VALUE_MODULE == 0 {
                continue;
            }
            let text = self.atoms.get(name);
            if text.first() != Some(&34) || text.len() < 2 {
                continue;
            }
            let pattern = &text[1..text.len() - 1];
            let mut stars = pattern.iter().enumerate().filter(|(_, &c)| c == 42);
            let (Some((star, _)), None) = (stars.next(), stars.next()) else { continue };
            let (head, tail) = (&pattern[..star], &pattern[star + 1..]);
            if reference.len() >= head.len() + tail.len() && reference.starts_with(head) && reference.ends_with(tail) && best.is_none_or(|(length, _)| head.len() > length) {
                best = Some((head.len(), symbol));
            }
        }
        best.map(|(_, symbol)| symbol)
    }

    fn is_side_effect_import(&self, specifier: Node) -> bool {
        let parent = self.parent(specifier);
        self.kind(parent) == k::IMPORT_DECLARATION && self.child(parent, F::ImportClause).is_none()
    }

    pub(crate) fn resolve_external_module_symbol(&mut self, module: SymbolId, dont_resolve_alias: bool) -> SymbolId {
        if module == 0 || self.symbol(module).exports == 0 {
            return 0;
        }
        let exports = self.symbol(module).exports;
        let export_equals = self.table_get(exports, self.names.export_equals);
        let resolved = self.resolve_symbol_ex(export_equals, dont_resolve_alias);
        let resolved = self.get_merged_symbol(resolved);
        let merged_module = self.get_merged_symbol(module);
        let exported = self.common_js_export_equals(resolved, merged_module);
        if exported != 0 {
            self.get_merged_symbol(exported)
        } else {
            module
        }
    }

    /// `getCommonJsExportEquals`: `module.exports = x` together with other `exports.y`.
    fn common_js_export_equals(&mut self, exported: SymbolId, module: SymbolId) -> SymbolId {
        if exported == 0 || exported == self.unknown_symbol || exported == module || self.symbol(exported).flags & sf::ALIAS != 0 {
            return exported;
        }
        let module_exports = self.symbol(module).exports;
        if self.table_len(module_exports) == 1 {
            return exported;
        }
        let existing = self.links(exported).cjs_exports_merged;
        if existing != 0 {
            return existing;
        }
        let merged = if self.symbol(exported).flags & sf::TRANSIENT != 0 { exported } else { self.clone_symbol(exported) };
        self.sym(merged).flags |= sf::VALUE_MODULE;
        if self.symbol(merged).exports == 0 {
            let table = self.create_symbol_table();
            self.sym(merged).exports = table;
        }
        let target = self.symbol(merged).exports;
        let export_equals = self.names.export_equals;
        for (name, s) in self.table_entries(module_exports) {
            if name == export_equals {
                continue;
            }
            let present = self.table_get(target, name);
            let value = if present != 0 { self.merge_symbol(present, s, false) } else { s };
            self.table_set(target, name, value);
        }
        if merged == exported {
            let links = self.links_mut(merged);
            links.resolved_exports = 0;
            links.resolved_members = 0;
        }
        self.links_mut(merged).cjs_exports_merged = merged;
        self.links_mut(exported).cjs_exports_merged = merged;
        merged
    }

    pub(crate) fn get_exports_of_module_worker(&mut self, module: SymbolId) -> TableId {
        let resolved = self.resolve_external_module_symbol(module, false);
        let mut visited = Vec::new();
        let mut stars = ExportStarNames::default();
        let table = self.visit_module_exports(resolved, &mut visited, Node::NONE, false, &mut stars);
        // A name that also comes by some other way is not type-only.
        for name in &stars.values {
            stars.type_only.remove(name);
        }
        if !stars.type_only.is_empty() {
            self.type_only_export_stars.insert(module, stars.type_only);
        }
        if table != 0 {
            table
        } else {
            self.empty_symbols
        }
    }

    fn visit_module_exports(
        &mut self,
        symbol: SymbolId,
        visited: &mut Vec<SymbolId>,
        star_from: Node,
        type_only: bool,
        stars: &mut ExportStarNames,
    ) -> TableId {
        if !type_only && symbol != 0 && self.symbol(symbol).exports != 0 {
            for (name, _) in self.table_entries(self.symbol(symbol).exports) {
                stars.values.insert(name);
            }
        }
        if symbol == 0 || self.symbol(symbol).exports == 0 || visited.contains(&symbol) {
            return 0;
        }
        visited.push(symbol);
        let exports = self.symbol(symbol).exports;
        let symbols = self.clone_table(exports);
        let star = self.table_get(exports, self.names.export_star);
        if star != 0 {
            let nested = self.create_symbol_table();
            // Name, the specifier that brought it in, and the statements that collide with it.
            let mut lookup: Vec<(Atom, Vec<u16>, Vec<Node>)> = Vec::new();
            for node in self.symbol(star).declarations.clone() {
                let specifier = self.child(node, F::ModuleSpecifier);
                let resolved = self.resolve_external_module_name(node, specifier, false);
                let type_star = type_only || self.tree(node).node(node.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY != 0;
                let exported = self.visit_module_exports(resolved, visited, node, type_star, stars);
                if exported == 0 {
                    continue;
                }
                let specifier_text = {
                    let tree = self.tree(specifier);
                    u::source_text_of_node(tree, self.source(specifier), specifier.id).to_vec()
                };
                for (name, source) in self.table_entries(exported) {
                    if self.atoms.get(name) == utf16("default").as_slice() {
                        continue;
                    }
                    let existing = self.table_get(nested, name);
                    if existing == 0 {
                        self.table_set(nested, name, source);
                        lookup.push((name, specifier_text.clone(), Vec::new()));
                    } else if self.resolve_symbol(existing) != self.resolve_symbol(source) {
                        if let Some(entry) = lookup.iter_mut().find(|e| e.0 == name) {
                            entry.2.push(node);
                        }
                    }
                }
            }
            for (name, specifier_text, duplicates) in lookup {
                if name == self.names.export_equals || duplicates.is_empty() || self.table_get(symbols, name) != 0 {
                    continue;
                }
                let text = self.atoms.get(name).to_vec();
                for node in duplicates {
                    self.error(node, d::Module_0_has_already_exported_a_member_named_1_Consider_explicitly_re_exporting_to_resolve_the_ambiguity, &[&specifier_text, &text]);
                }
            }
            for (name, source) in self.table_entries(nested) {
                if self.atoms.get(name) != utf16("default").as_slice() && self.table_get(symbols, name) == 0 {
                    self.table_set(symbols, name, source);
                }
            }
        }
        if star_from.is_some() && self.tree(star_from).node(star_from.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY != 0 {
            for (name, _) in self.table_entries(symbols) {
                stars.type_only.insert(name, star_from);
            }
        }
        symbols
    }

    // What aliases stand for.

    pub(crate) fn get_target_of_alias_declaration(&mut self, node: Node, dont_resolve_alias: bool) -> SymbolId {
        let target = self.get_target_of_alias_declaration_worker(node, dont_resolve_alias);
        // TypeScript records at each of these whether the alias passed through a type-only one.
        if !matches!(self.kind(node), k::PROPERTY_ASSIGNMENT | k::SHORTHAND_PROPERTY_ASSIGNMENT) {
            self.mark_symbol_of_alias_declaration_if_type_only(node, 0, target, false);
        }
        target
    }

    /// The symbol an alias names, which may be another alias.
    pub(crate) fn get_immediate_aliased_symbol(&mut self, symbol: SymbolId) -> SymbolId {
        let declaration = self.get_declaration_of_alias_symbol(symbol);
        if declaration.is_none() {
            return 0;
        }
        self.get_target_of_alias_declaration(declaration, true)
    }

    fn get_target_of_alias_declaration_worker(&mut self, node: Node, dont_resolve_alias: bool) -> SymbolId {
        match self.kind(node) {
            k::IMPORT_EQUALS_DECLARATION | k::VARIABLE_DECLARATION => self.get_target_of_import_equals_declaration(node, dont_resolve_alias),
            k::IMPORT_CLAUSE => {
                let declaration = self.parent(node);
                let specifier = self.child(declaration, F::ModuleSpecifier);
                let module = self.resolve_external_module_name(node, specifier, false);
                if module != 0 {
                    self.get_target_of_module_default(module, node, dont_resolve_alias)
                } else {
                    0
                }
            }
            k::NAMESPACE_IMPORT => {
                let declaration = self.parent(self.parent(node));
                let specifier = self.child(declaration, F::ModuleSpecifier);
                let module = self.resolve_external_module_name(node, specifier, false);
                self.resolve_es_module_symbol(module, specifier, dont_resolve_alias, false)
            }
            k::NAMESPACE_EXPORT => {
                let declaration = self.parent(node);
                let specifier = self.child(declaration, F::ModuleSpecifier);
                if specifier.is_none() {
                    return 0;
                }
                let module = self.resolve_external_module_name(node, specifier, false);
                self.resolve_es_module_symbol(module, specifier, dont_resolve_alias, false)
            }
            k::IMPORT_SPECIFIER | k::BINDING_ELEMENT => self.get_target_of_import_specifier(node, dont_resolve_alias),
            k::EXPORT_SPECIFIER => self.get_target_of_export_specifier(node, ALL_MEANINGS, dont_resolve_alias),
            k::EXPORT_ASSIGNMENT | k::BINARY_EXPRESSION => {
                let expression =
                    if self.kind(node) == k::EXPORT_ASSIGNMENT { self.expression(node) } else { self.child(node, F::Right) };
                self.get_target_of_alias_like_expression(expression, dont_resolve_alias)
            }
            k::NAMESPACE_EXPORT_DECLARATION => {
                let parent = self.parent(node);
                let symbol = self.node_symbol(parent);
                self.resolve_external_module_symbol(symbol, dont_resolve_alias)
            }
            k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                let name = self.name(node);
                self.resolve_entity_name(name, ALL_MEANINGS, true, dont_resolve_alias, Node::NONE)
            }
            k::PROPERTY_ASSIGNMENT => {
                let initializer = self.initializer(node);
                self.get_target_of_alias_like_expression(initializer, dont_resolve_alias)
            }
            k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION => {
                let parent = self.parent(node);
                if self.kind(parent) != k::BINARY_EXPRESSION
                    || self.child(parent, F::Left) != node
                    || self.operator(parent) != k::EQUALS_TOKEN
                {
                    return 0;
                }
                let right = self.child(parent, F::Right);
                self.get_target_of_alias_like_expression(right, dont_resolve_alias)
            }
            _ => self.unported("alias targets of this kind"),
        }
    }

    /// The `"m"` of `const x = require("m")` or `require("m").y`.
    fn require_argument_of_declaration(&mut self, node: Node) -> Node {
        if self.kind(node) != k::VARIABLE_DECLARATION || !self.is_in_js_file(node) {
            return Node::NONE;
        }
        let mut call = self.initializer(node);
        while call.is_some() && u::is_access_expression(self.tree(call), call.id) {
            call = self.expression(call);
        }
        if call.is_none() || !self.is_require_call(call, true) {
            return Node::NONE;
        }
        self.elements(call, F::Arguments)[0]
    }

    /// `const x = require("m")` and `const x = require("m").y` of JavaScript.
    fn get_target_of_require_declaration(&mut self, node: Node) -> SymbolId {
        let initializer = self.initializer(node);
        if initializer.is_some() && self.kind(initializer) == k::PROPERTY_ACCESS_EXPRESSION {
            let mut call = self.expression(initializer);
            while matches!(self.kind(call), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) {
                call = self.expression(call);
            }
            let Some(&specifier) = self.elements(call, F::Arguments).first() else { return 0 };
            let name = self.name(initializer);
            if self.kind(name) != k::IDENTIFIER {
                return 0;
            }
            let module = self.resolve_external_module_name(specifier, specifier, false);
            let t = if module != 0 {
                let resolved = self.resolve_external_module_symbol(module, false);
                if resolved != 0 { self.get_type_of_symbol(resolved) } else { self.intrinsics.any }
            } else {
                self.intrinsics.any
            };
            let text = self.text(name);
            let property = self.get_property_of_type(t, text);
            return if property != 0 { self.resolve_symbol(property) } else { 0 };
        }
        let specifier = if initializer.is_some() && self.kind(initializer) == k::CALL_EXPRESSION {
            self.elements(initializer, F::Arguments).first().copied()
        } else {
            None
        };
        let Some(specifier) = specifier else { return 0 };
        let immediate = self.resolve_external_module_name(node, specifier, false);
        let resolved = self.resolve_external_module_symbol(immediate, false);
        self.mark_symbol_of_alias_declaration_if_type_only(node, immediate, resolved, false);
        resolved
    }

    fn get_target_of_import_equals_declaration(&mut self, node: Node, dont_resolve_alias: bool) -> SymbolId {
        if self.kind(node) == k::VARIABLE_DECLARATION {
            return self.get_target_of_require_declaration(node);
        }
        let reference = self.child(node, F::ModuleReference);
        if self.kind(reference) == k::EXTERNAL_MODULE_REFERENCE {
            let specifier = self.expression(reference);
            let immediate = self.resolve_external_module_name(node, specifier, false);
            let resolved = self.resolve_external_module_symbol(immediate, false);
            let module_kind = self.program.options.emit_module_kind();
            if resolved != 0 && (102..=199).contains(&module_kind) {
                let name = self.atom("module.exports");
                let exported = self.get_export_of_module(node, resolved, name, dont_resolve_alias);
                if exported != 0 {
                    return exported;
                }
            }
            return resolved;
        }
        let resolved = self.get_symbol_of_part_of_right_hand_side_of_import_equals(reference, dont_resolve_alias);
        if self.mark_symbol_of_alias_declaration_if_type_only(node, 0, resolved, false)
            && !self.is_type_only_import_or_export_declaration(node)
        {
            let symbol = self.get_symbol_of_declaration(node);
            let type_only = self.get_type_only_alias_declaration(symbol, 0);
            if type_only.is_some() {
                let kind = self.kind(type_only);
                let export = matches!(kind, k::EXPORT_SPECIFIER | k::EXPORT_DECLARATION);
                let message = if export {
                    d::An_import_alias_cannot_reference_a_declaration_that_was_exported_using_export_type
                } else {
                    d::An_import_alias_cannot_reference_a_declaration_that_was_imported_using_import_type
                };
                let related = if export { d::_0_was_exported_here } else { d::_0_was_imported_here };
                let name = if kind == k::EXPORT_DECLARATION {
                    utf16("*")
                } else {
                    let name = self.name(type_only);
                    self.atoms.get(self.text(name)).to_vec()
                };
                let index = self.error(reference, message, &[]);
                let related = self.diagnostic_for_node(type_only, related, &[&name]);
                self.diagnostics[index].related.push(related);
            }
        }
        resolved
    }

    pub(crate) fn is_type_only_import_or_export_declaration(&self, node: Node) -> bool {
        let type_only = |n: Node| self.tree(n).node(n.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY != 0;
        match self.kind(node) {
            k::IMPORT_SPECIFIER => type_only(node) || type_only(self.parent(self.parent(node))),
            k::NAMESPACE_IMPORT => type_only(self.parent(node)),
            k::IMPORT_CLAUSE | k::IMPORT_EQUALS_DECLARATION => type_only(node),
            k::EXPORT_SPECIFIER => type_only(node) || type_only(self.parent(self.parent(node))),
            k::EXPORT_DECLARATION => {
                type_only(node)
                    && self.child(node, F::ModuleSpecifier).is_some()
                    && self.child(node, F::ExportClause).is_none()
            }
            k::NAMESPACE_EXPORT => type_only(self.parent(node)),
            _ => false,
        }
    }

    pub(crate) fn mark_symbol_of_alias_declaration_if_type_only(
        &mut self,
        declaration: Node,
        immediate: SymbolId,
        target: SymbolId,
        overwrite_empty: bool,
    ) -> bool {
        self.mark_alias_type_only(declaration, immediate, target, overwrite_empty, None)
    }

    /// The same, for a name that may have come through `export type *`.
    fn mark_alias_type_only(
        &mut self,
        declaration: Node,
        immediate: SymbolId,
        target: SymbolId,
        overwrite_empty: bool,
        export_star: Option<(Node, Atom)>,
    ) -> bool {
        if declaration.is_none() || self.kind(declaration) == k::PROPERTY_ACCESS_EXPRESSION {
            return false;
        }
        let source = self.get_symbol_of_declaration(declaration);
        if source == 0 {
            return false;
        }
        if self.is_type_only_import_or_export_declaration(declaration) {
            self.links_mut(source).type_only_declaration = Some(declaration);
            return true;
        }
        if let Some((star, name)) = export_star {
            self.links_mut(source).type_only_declaration = Some(star);
            if self.symbol(source).name != name {
                self.links_mut(source).type_only_export_star_name = name;
            }
            return true;
        }
        self.mark_type_only_from(source, immediate, overwrite_empty)
            || self.mark_type_only_from(source, target, overwrite_empty)
    }

    fn mark_type_only_from(&mut self, source: SymbolId, target: SymbolId, overwrite_empty: bool) -> bool {
        let current = self.links(source).type_only_declaration;
        if target != 0 && (current.is_none() || overwrite_empty && current == Some(Node::NONE)) {
            let exports = self.symbol(target).exports;
            let equals = if exports != 0 { self.table_get(exports, self.names.export_equals) } else { 0 };
            let export = if equals != 0 { equals } else { target };
            let declarations = self.symbol(export).declarations.clone();
            let type_only = declarations
                .into_iter()
                .find(|&d| self.is_type_only_import_or_export_declaration(d))
                .or_else(|| self.links(export).type_only_declaration)
                .unwrap_or(Node::NONE);
            self.links_mut(source).type_only_declaration = Some(type_only);
        }
        self.links(source).type_only_declaration.is_some_and(|n| n.is_some())
    }

    /// The type-only declaration an alias passes through; with `include`, only if what it stands
    /// for has one of those meanings.
    pub(crate) fn get_type_only_alias_declaration(&mut self, symbol: SymbolId, include: u32) -> Node {
        if self.symbol(symbol).flags & sf::ALIAS == 0 {
            return Node::NONE;
        }
        if self.links(symbol).type_only_declaration.is_none() {
            self.links_mut(symbol).type_only_declaration = Some(Node::NONE);
            let resolved = self.resolve_symbol(symbol);
            let first = self.symbol(symbol).declarations.first().copied().unwrap_or(Node::NONE);
            let alias = self.get_declaration_of_alias_symbol(symbol);
            let immediate = if alias.is_some() { self.get_target_of_alias_declaration(alias, true) } else { 0 };
            self.mark_symbol_of_alias_declaration_if_type_only(first, immediate, resolved, true);
        }
        let declaration = self.links(symbol).type_only_declaration.unwrap_or(Node::NONE);
        if include == 0 || declaration.is_none() {
            return declaration;
        }
        let target = if self.kind(declaration) == k::EXPORT_DECLARATION {
            let star = self.node_symbol(declaration);
            let module = self.symbol(star).parent;
            let exports = self.get_exports_of_module(module);
            let written = self.links(symbol).type_only_export_star_name;
            let name = if written == Atom::default() { self.symbol(symbol).name } else { written };
            let found = self.table_get(exports, name);
            self.resolve_symbol(found)
        } else {
            let symbol = self.get_symbol_of_declaration(declaration);
            self.resolve_alias(symbol)
        };
        if self.get_symbol_flags(target) & include != 0 {
            declaration
        } else {
            Node::NONE
        }
    }

    pub(crate) fn get_symbol_of_part_of_right_hand_side_of_import_equals(&mut self, name: Node, dont_resolve_alias: bool) -> SymbolId {
        let mut entity = name;
        if self.kind(entity) == k::IDENTIFIER && self.is_right_side_of_qualified_name(entity) {
            entity = self.parent(entity);
        }
        if self.kind(entity) == k::IDENTIFIER || self.kind(self.parent(entity)) == k::QUALIFIED_NAME {
            self.resolve_entity_name(entity, sf::NAMESPACE, false, dont_resolve_alias, Node::NONE)
        } else {
            self.resolve_entity_name(entity, sf::VALUE | sf::TYPE | sf::NAMESPACE, false, dont_resolve_alias, Node::NONE)
        }
    }

    fn is_right_side_of_qualified_name(&self, node: Node) -> bool {
        let parent = self.parent(node);
        self.kind(parent) == k::QUALIFIED_NAME && self.child(parent, F::Right) == node
    }

    fn resolve_export_by_name(&mut self, module: SymbolId, name: Atom, dont_resolve_alias: bool) -> SymbolId {
        let exports = self.symbol(module).exports;
        if exports == 0 {
            return 0;
        }
        let export_value = self.table_get(exports, self.names.export_equals);
        let symbol = if export_value != 0 {
            let t = self.get_type_of_symbol(export_value);
            self.get_property_of_type(t, name)
        } else {
            self.table_get(exports, name)
        };
        self.resolve_symbol_ex(symbol, dont_resolve_alias)
    }

    fn can_have_synthetic_default(&mut self, file: Node, module: SymbolId, dont_resolve_alias: bool, usage: Node) -> bool {
        if file.is_some() && usage.is_some() {
            let mode = self.emit_syntax_for(usage);
            if mode != 0 {
                let target = self.program.files[file.file as usize].implied_format;
                if mode == 99 && target == 1 && matches!(self.program.options.emit_module_kind(), 100..=199) {
                    return true;
                }
                if mode == 99 && target == 99 {
                    return false;
                }
            }
        }
        if !self.program.options.allow_synthetic_default_imports() {
            return false;
        }
        if file.is_none() || self.tree(file).is_declaration_file {
            let default = self.atom("default");
            let default_export = self.resolve_export_by_name(module, default, true);
            if default_export != 0 && self.symbol(default_export).declarations.clone().into_iter().any(|d| self.is_syntactic_default(d)) {
                return false;
            }
            let es_module = self.atom("___esModule");
            return self.resolve_export_by_name(module, es_module, dont_resolve_alias) == 0;
        }
        let is_js = matches!(self.tree(file).script_kind, 1 | 2);
        if !is_js {
            return self.has_export_assignment_symbol(module);
        }
        // A script written with `import` or `export` has its own default or none.
        let indicator = self.tree(file).external_module_indicator;
        if indicator != 0 && indicator != ferroedit_ts_syntax::ast::FORCED_MODULE {
            return false;
        }
        let es_module = self.atom("___esModule");
        self.resolve_export_by_name(module, es_module, dont_resolve_alias) == 0
    }

    fn is_syntactic_default(&self, node: Node) -> bool {
        self.kind(node) == k::EXPORT_ASSIGNMENT && self.tree(node).node(node.id).bits & ferroedit_ts_syntax::ast::bits::EXPORT_EQUALS == 0
            || self.has_modifier(node, mf::DEFAULT)
            || matches!(self.kind(node), k::EXPORT_SPECIFIER | k::NAMESPACE_EXPORT)
    }

    pub(crate) fn has_export_assignment_symbol(&mut self, module: SymbolId) -> bool {
        let exports = self.symbol(module).exports;
        exports != 0 && self.table_get(exports, self.names.export_equals) != 0
    }

    fn get_module_specifier_for_import_or_export(&self, node: Node) -> Node {
        match self.kind(node) {
            k::IMPORT_CLAUSE => self.child(self.parent(node), F::ModuleSpecifier),
            k::IMPORT_EQUALS_DECLARATION => {
                let reference = self.child(node, F::ModuleReference);
                if self.kind(reference) == k::EXTERNAL_MODULE_REFERENCE {
                    self.expression(reference)
                } else {
                    Node::NONE
                }
            }
            k::NAMESPACE_IMPORT => self.child(self.parent(self.parent(node)), F::ModuleSpecifier),
            k::IMPORT_SPECIFIER => self.child(self.parent(self.parent(self.parent(node))), F::ModuleSpecifier),
            k::EXPORT_SPECIFIER => self.child(self.parent(self.parent(node)), F::ModuleSpecifier),
            _ => Node::NONE,
        }
    }

    pub(crate) fn source_file_of_module(&self, module: SymbolId) -> Node {
        self.symbol(module).declarations.iter().copied().find(|&d| self.kind(d) == k::SOURCE_FILE).unwrap_or(Node::NONE)
    }

    fn get_target_of_module_default(&mut self, module: SymbolId, node: Node, dont_resolve_alias: bool) -> SymbolId {
        let file = self.source_file_of_module(module);
        let specifier = self.get_module_specifier_for_import_or_export(node);
        let module_kind = self.program.options.emit_module_kind();
        let export_default = if self.is_shorthand_ambient_module(module) {
            module
        } else if file.is_some() && specifier.is_some() && matches!(module_kind, 102..=199) && self.emit_syntax_for(specifier) == 1
            && self.program.files[file.file as usize].implied_format == 99
            && {
                let name = self.atom("module.exports");
                self.resolve_export_by_name(module, name, dont_resolve_alias) != 0
            }
        {
            let name = self.atom("module.exports");
            let exported = self.resolve_export_by_name(module, name, dont_resolve_alias);
            if !self.program.options.es_module_interop() {
                let module_name = self.symbol_to_string(module);
                let option = utf16("esModuleInterop");
                let declared = self.name(node);
                self.error(declared, d::Module_0_can_only_be_default_imported_using_the_1_flag, &[&module_name, &option]);
                return 0;
            }
            self.mark_symbol_of_alias_declaration_if_type_only(node, exported, 0, false);
            return exported;
        } else {
            let default = self.atom("default");
            self.resolve_export_by_name(module, default, dont_resolve_alias)
        };
        if specifier.is_none() {
            return export_default;
        }
        let default_only = self.is_only_importable_as_default(specifier);
        let synthetic = self.can_have_synthetic_default(file, module, dont_resolve_alias, specifier);
        if export_default == 0 && !synthetic && !default_only {
            if self.has_export_assignment_symbol(module) && !self.program.options.allow_synthetic_default_imports() {
                let option = utf16(if module_kind >= 5 { "allowSyntheticDefaultImports" } else { "esModuleInterop" });
                let exports = self.symbol(module).exports;
                let export_equals = self.table_get(exports, self.names.export_equals);
                let assignment = self.symbol(export_equals).value_declaration;
                let name = self.name(node);
                let module_name = self.symbol_to_string(module);
                let index = self.error(name, d::Module_0_can_only_be_default_imported_using_the_1_flag, &[&module_name, &option]);
                if assignment.is_some() {
                    let related = self.diagnostic_for_node(assignment, d::This_module_is_declared_with_export_and_can_only_be_used_with_a_default_import_when_using_the_0_flag, &[&option]);
                    self.diagnostics[index].related.push(related);
                }
            } else if self.kind(node) == k::IMPORT_CLAUSE {
                self.report_non_default_export(module, node);
            } else {
                let property = self.child(node, F::PropertyName);
                let name = if property.is_some() { property } else { self.name(node) };
                self.error_no_module_member_symbol(module, module, node, name);
            }
        } else if synthetic || default_only {
            let mut resolved = self.resolve_external_module_symbol(module, dont_resolve_alias);
            if resolved == 0 {
                resolved = self.resolve_symbol_ex(module, dont_resolve_alias);
            }
            return resolved;
        }
        export_default
    }

    pub(crate) fn is_shorthand_ambient_module(&self, module: SymbolId) -> bool {
        let declaration = self.symbol(module).value_declaration;
        declaration.is_some() && self.kind(declaration) == k::MODULE_DECLARATION && self.body(declaration).is_none()
    }

    fn report_non_default_export(&mut self, module: SymbolId, node: Node) {
        let exports = self.symbol(module).exports;
        let symbol = self.node_symbol(node);
        let name = self.name(node);
        let module_name = self.symbol_to_string(module);
        if exports != 0 && self.table_get(exports, self.symbol(symbol).name) != 0 {
            let symbol_name = self.symbol_to_string(symbol);
            self.error(name, d::Module_0_has_no_default_export_Did_you_mean_to_use_import_1_from_0_instead, &[&module_name, &symbol_name]);
            return;
        }
        let index = self.error(name, d::Module_0_has_no_default_export, &[&module_name]);
        let star = if exports != 0 { self.table_get(exports, self.names.export_star) } else { 0 };
        if star != 0 {
            let default = self.atom("default");
            let found = self.symbol(star).declarations.clone().into_iter().find(|&decl| {
                if self.kind(decl) != k::EXPORT_DECLARATION {
                    return false;
                }
                let specifier = self.child(decl, F::ModuleSpecifier);
                if specifier.is_none() {
                    return false;
                }
                let resolved = self.resolve_external_module_name(decl, specifier, false);
                resolved != 0 && self.symbol(resolved).exports != 0 && {
                    let exports = self.symbol(resolved).exports;
                    self.table_get(exports, default) != 0
                }
            });
            if let Some(found) = found {
                let related = self.diagnostic_for_node(found, d::export_Asterisk_does_not_re_export_a_default, &[]);
                self.diagnostics[index].related.push(related);
            }
        }
    }

    fn get_export_of_module(&mut self, specifier: Node, symbol: SymbolId, name: Atom, dont_resolve_alias: bool) -> SymbolId {
        if self.symbol(symbol).flags & sf::MODULE == 0 {
            return 0;
        }
        let exports = self.get_exports_of_symbol(symbol);
        let found = self.table_get(exports, name);
        let resolved = self.resolve_symbol_ex(found, dont_resolve_alias);
        let star = self.type_only_export_stars.get(&symbol).and_then(|names| names.get(&name)).copied();
        self.mark_alias_type_only(specifier, found, resolved, false, star.map(|star| (star, name)));
        resolved
    }

    fn get_property_of_variable(&mut self, symbol: SymbolId, name: Atom) -> SymbolId {
        if self.symbol(symbol).flags & sf::VARIABLE == 0 {
            return 0;
        }
        let declaration = self.symbol(symbol).value_declaration;
        let type_node = self.type_node(declaration);
        if type_node.is_none() {
            return 0;
        }
        let t = self.get_type_from_type_node(type_node);
        let property = self.get_property_of_type(t, name);
        self.resolve_symbol(property)
    }

    fn combine_value_and_type_symbols(&mut self, value: SymbolId, type_: SymbolId) -> SymbolId {
        if value == self.unknown_symbol && type_ == self.unknown_symbol {
            return self.unknown_symbol;
        }
        if self.symbol(value).flags & (sf::TYPE | sf::NAMESPACE) != 0 {
            return value;
        }
        let flags = self.symbol(value).flags | self.symbol(type_).flags;
        let name = self.symbol(value).name;
        let result = self.create_symbol(flags, name);
        let mut declarations = self.symbol(value).declarations.clone();
        for d in self.symbol(type_).declarations.clone() {
            if !declarations.contains(&d) {
                declarations.push(d);
            }
        }
        let parent = self.symbol(value).parent;
        let parent = if parent != 0 { parent } else { self.symbol(type_).parent };
        let value_declaration = self.symbol(value).value_declaration;
        let members = self.symbol(type_).members;
        let exports = self.symbol(value).exports;
        let members = if members != 0 { self.clone_table(members) } else { 0 };
        let exports = if exports != 0 { self.clone_table(exports) } else { 0 };
        let symbol = self.sym(result);
        symbol.declarations = declarations;
        symbol.parent = parent;
        symbol.value_declaration = value_declaration;
        symbol.members = members;
        symbol.exports = exports;
        result
    }

    pub(crate) fn get_external_module_member(&mut self, node: Node, specifier: Node, dont_resolve_alias: bool) -> SymbolId {
        let mut module_specifier = self.require_argument_of_declaration(node);
        if module_specifier.is_none() {
            module_specifier = self.child(node, F::ModuleSpecifier);
        }
        let module = self.resolve_external_module_name(node, module_specifier, false);
        let property = if self.kind(specifier) == k::PROPERTY_ACCESS_EXPRESSION {
            Node::NONE
        } else {
            self.child(specifier, F::PropertyName)
        };
        let name = if property.is_some() { property } else { self.name(specifier) };
        if !matches!(self.kind(name), k::IDENTIFIER | k::STRING_LITERAL) {
            return 0;
        }
        let name_text = self.text(name);
        let is_default = self.text_u16(name) == utf16("default").as_slice();
        let suppress = is_default && self.program.options.allow_synthetic_default_imports();
        let target = self.resolve_es_module_symbol(module, module_specifier, false, suppress);
        if target == 0 {
            return 0;
        }
        if self.is_shorthand_ambient_module(module) {
            return module;
        }
        let exports = self.symbol(module).exports;
        let from_variable = if module != 0 && exports != 0 && self.table_get(exports, self.names.export_equals) != 0 {
            let t = self.get_type_of_symbol(target);
            self.get_property_of_type(t, name_text)
        } else {
            self.get_property_of_variable(target, name_text)
        };
        let from_variable = self.resolve_symbol_ex(from_variable, dont_resolve_alias);
        let mut from_module = self.get_export_of_module(specifier, target, name_text, dont_resolve_alias);
        if from_module == 0 && is_default {
            let file = self.source_file_of_module(module);
            if self.can_have_synthetic_default(file, module, dont_resolve_alias, specifier) {
                from_module = self.resolve_external_module_symbol(module, dont_resolve_alias);
                if from_module == 0 {
                    from_module = self.resolve_symbol_ex(module, dont_resolve_alias);
                }
            }
        }
        let symbol = if from_module != 0 && from_variable != 0 && from_module != from_variable {
            self.combine_value_and_type_symbols(from_variable, from_module)
        } else if from_module != 0 {
            from_module
        } else {
            from_variable
        };
        if symbol == 0 {
            self.error_no_module_member_symbol(module, target, node, name);
        }
        symbol
    }

    fn error_no_module_member_symbol(&mut self, module: SymbolId, target: SymbolId, node: Node, name: Node) {
        // A file's module is named as the importing file writes it.
        let mut statement = node;
        while statement.is_some() && self.child(statement, F::ModuleSpecifier).is_none() {
            statement = self.parent(statement);
        }
        let module_name = if statement.is_some()
            && self.symbol(module).parent == 0
            && self.get_declaration_of_kind(module, k::SOURCE_FILE).is_some()
        {
            let specifier = self.child(statement, F::ModuleSpecifier);
            let mut quoted = vec![u16::from(b'"')];
            quoted.extend_from_slice(&self.text_u16(specifier));
            quoted.push(u16::from(b'"'));
            quoted
        } else {
            self.get_fully_qualified_name(module)
        };
        let declaration_name = self.declaration_name_to_string(name);
        let suggestion = if self.kind(name) == k::IDENTIFIER && self.symbol(target).flags & sf::MODULE != 0 {
            let exports = self.get_exports_of_symbol(target);
            let candidates: Vec<SymbolId> = self.table_entries(exports).into_iter().map(|(_, s)| s).collect();
            let text = self.text_u16(name).to_vec();
            self.get_spelling_suggestion_for_name(&text, &candidates, sf::MODULE_MEMBER)
        } else {
            0
        };
        if suggestion != 0 {
            let suggested = self.symbol_to_string(suggestion);
            let index = self.error(name, d::_0_has_no_exported_member_named_1_Did_you_mean_2, &[&module_name, &declaration_name, &suggested]);
            let declaration = self.symbol(suggestion).value_declaration;
            if declaration.is_some() {
                let related = self.diagnostic_for_node(declaration, d::_0_is_declared_here, &[&suggested]);
                self.diagnostics[index].related.push(related);
            }
            return;
        }
        let exports = self.symbol(module).exports;
        let default = self.atom("default");
        if exports != 0 && self.table_get(exports, default) != 0 {
            self.error(name, d::Module_0_has_no_exported_member_1_Did_you_mean_to_use_import_1_from_0_instead, &[&module_name, &declaration_name]);
        } else {
            self.report_non_exported_member(node, name, &declaration_name, module, &module_name);
        }
    }

    fn report_non_exported_member(&mut self, node: Node, name: Node, declaration_name: &[u16], module: SymbolId, module_name: &[u16]) {
        let value_declaration = self.symbol(module).value_declaration;
        let locals = if value_declaration.is_some() { self.node_locals(value_declaration) } else { 0 };
        let text = self.text(name);
        let local = if locals != 0 { self.table_get(locals, text) } else { 0 };
        let exports = self.symbol(module).exports;
        if local == 0 {
            self.error(name, d::Module_0_has_no_exported_member_1, &[module_name, declaration_name]);
            return;
        }
        let export_equals = if exports != 0 { self.table_get(exports, self.names.export_equals) } else { 0 };
        if export_equals != 0 {
            if self.get_symbol_if_same_reference(export_equals, local) != 0 {
                self.report_invalid_import_equals_export_member(node, name, declaration_name, module_name);
            } else {
                self.error(name, d::Module_0_has_no_exported_member_1, &[module_name, declaration_name]);
            }
            return;
        }
        let symbols: Vec<SymbolId> = if exports != 0 { self.table_entries(exports).into_iter().map(|(_, s)| s).collect() } else { Vec::new() };
        let exported = symbols.into_iter().find(|&s| self.get_symbol_if_same_reference(s, local) != 0);
        let index = match exported {
            Some(exported) => {
                let as_name = self.symbol_to_string(exported);
                self.error(name, d::Module_0_declares_1_locally_but_it_is_exported_as_2, &[module_name, declaration_name, &as_name])
            }
            None => self.error(name, d::Module_0_declares_1_locally_but_it_is_not_exported, &[module_name, declaration_name]),
        };
        for (i, declaration) in self.symbol(local).declarations.clone().into_iter().enumerate() {
            let message = if i == 0 { d::_0_is_declared_here } else { d::and_here };
            let related = self.diagnostic_for_node(declaration, message, &[declaration_name]);
            self.diagnostics[index].related.push(related);
        }
    }

    fn get_symbol_if_same_reference(&mut self, a: SymbolId, b: SymbolId) -> SymbolId {
        let a_resolved = self.resolve_symbol(a);
        let a_merged = self.get_merged_symbol(a_resolved);
        let b_resolved = self.resolve_symbol(b);
        if a_merged == self.get_merged_symbol(b_resolved) {
            a
        } else {
            0
        }
    }

    fn report_invalid_import_equals_export_member(&mut self, node: Node, name: Node, declaration_name: &[u16], module_name: &[u16]) {
        let interop = self.program.options.es_module_interop();
        if self.program.options.emit_module_kind() >= 5 {
            let message = if interop {
                d::_0_can_only_be_imported_by_using_a_default_import
            } else {
                d::_0_can_only_be_imported_by_turning_on_the_esModuleInterop_flag_and_using_a_default_import
            };
            self.error(name, message, &[declaration_name]);
        } else if self.is_in_js_file(node) {
            let message = if interop {
                d::_0_can_only_be_imported_by_using_a_require_call_or_by_using_a_default_import
            } else {
                d::_0_can_only_be_imported_by_using_a_require_call_or_by_turning_on_the_esModuleInterop_flag_and_using_a_default_import
            };
            self.error(name, message, &[declaration_name]);
        } else {
            let message = if interop {
                d::_0_can_only_be_imported_by_using_import_1_require_2_or_a_default_import
            } else {
                d::_0_can_only_be_imported_by_using_import_1_require_2_or_by_turning_on_the_esModuleInterop_flag_and_using_a_default_import
            };
            self.error(name, message, &[declaration_name, declaration_name, module_name]);
        }
    }

    fn get_target_of_import_specifier(&mut self, node: Node, dont_resolve_alias: bool) -> SymbolId {
        let property = self.child(node, F::PropertyName);
        let name = if property.is_some() { property } else { self.name(node) };
        if self.text_u16(name) == utf16("default").as_slice() {
            let specifier = self.get_module_specifier_for_import_or_export(node);
            if specifier.is_some() {
                let module = self.resolve_external_module_name(node, specifier, false);
                if module != 0 {
                    return self.get_target_of_module_default(module, node, dont_resolve_alias);
                }
            }
        }
        if self.kind(node) != k::BINDING_ELEMENT {
            let root = self.parent(self.parent(self.parent(node)));
            return self.get_external_module_member(root, node, dont_resolve_alias);
        }
        let root = self.at(node, u::root_declaration(self.tree(node), node.id));
        // `const { a } = require("m").b`
        let initializer = if self.kind(root) == k::VARIABLE_DECLARATION { self.initializer(root) } else { Node::NONE };
        let access = if initializer.is_some() && self.kind(initializer) == k::PROPERTY_ACCESS_EXPRESSION {
            initializer
        } else {
            Node::NONE
        };
        let specifier = if access.is_some() { access } else { node };
        let resolved = self.get_external_module_member(root, specifier, dont_resolve_alias);
        let property = self.child(node, F::PropertyName);
        let name = if property.is_some() { property } else { self.name(node) };
        if access.is_some() && resolved != 0 && self.kind(name) == k::IDENTIFIER {
            let t = self.get_type_of_symbol(resolved);
            let text = self.text(name);
            let found = self.get_property_of_type(t, text);
            return self.resolve_symbol_ex(found, dont_resolve_alias);
        }
        resolved
    }

    pub(crate) fn get_target_of_export_specifier(&mut self, node: Node, meaning: u32, dont_resolve_alias: bool) -> SymbolId {
        let property = self.child(node, F::PropertyName);
        let name = if property.is_some() { property } else { self.name(node) };
        if self.text_u16(name) == utf16("default").as_slice() {
            let specifier = self.get_module_specifier_for_import_or_export(node);
            if specifier.is_some() {
                let module = self.resolve_external_module_name(node, specifier, false);
                if module != 0 {
                    return self.get_target_of_module_default(module, node, dont_resolve_alias);
                }
            }
        }
        let declaration = self.parent(self.parent(node));
        if self.child(declaration, F::ModuleSpecifier).is_some() {
            self.get_external_module_member(declaration, node, dont_resolve_alias)
        } else if self.kind(name) == k::STRING_LITERAL {
            0
        } else {
            self.resolve_entity_name(name, meaning, false, dont_resolve_alias, Node::NONE)
        }
    }

    fn get_target_of_alias_like_expression(&mut self, expression: Node, dont_resolve_alias: bool) -> SymbolId {
        if self.kind(expression) == k::CLASS_EXPRESSION {
            let t = self.check_expression_cached(expression, 0);
            return self.ty(t).symbol;
        }
        let entity_name = matches!(self.kind(expression), k::IDENTIFIER | k::QUALIFIED_NAME)
            || u::is_entity_name_expression(self.tree(expression), expression.id);
        if !entity_name {
            return 0;
        }
        let alias = self.resolve_entity_name(expression, ALL_MEANINGS, true, dont_resolve_alias, Node::NONE);
        if alias != 0 {
            return alias;
        }
        self.check_expression_cached(expression, 0);
        self.node_links(expression).resolved_symbol.unwrap_or(0)
    }

    pub(crate) fn resolve_es_module_symbol(&mut self, module: SymbolId, referencing: Node, dont_resolve_alias: bool, suppress: bool) -> SymbolId {
        let symbol = self.resolve_external_module_symbol(module, dont_resolve_alias);
        if !dont_resolve_alias && symbol != 0 {
            if !suppress
                && self.symbol(symbol).flags & (sf::MODULE | sf::VARIABLE) == 0
                && self.get_declaration_of_kind(symbol, k::SOURCE_FILE).is_none()
            {
                let option = utf16(if self.program.options.emit_module_kind() >= 5 { "allowSyntheticDefaultImports" } else { "esModuleInterop" });
                self.error(referencing, d::This_module_can_only_be_referenced_with_ECMAScript_imports_Slashexports_by_turning_on_the_0_flag_and_referencing_its_default_export, &[&option]);
                return symbol;
            }
            let parent = self.parent(referencing);
            let namespace_import = self.kind(parent) == k::IMPORT_DECLARATION && {
                let clause = self.child(parent, F::ImportClause);
                clause.is_some() && {
                    let bindings = self.child(clause, F::NamedBindings);
                    bindings.is_some() && self.kind(bindings) == k::NAMESPACE_IMPORT
                }
            };
            let import_call = self.kind(parent) == k::CALL_EXPRESSION && self.kind(self.expression(parent)) == k::IMPORT_KEYWORD;
            if namespace_import || import_call {
                let reference = if import_call {
                    self.elements(parent, F::Arguments).first().copied().unwrap_or(Node::NONE)
                } else {
                    self.child(parent, F::ModuleSpecifier)
                };
                if reference.is_none() {
                    return symbol;
                }
                let t = self.get_type_of_symbol(symbol);
                if self.is_only_importable_as_default(reference) && !self.is_error_type(t) {
                    let wrapper = self.default_property_wrapper(symbol, module, 0);
                    return self.clone_type_as_module_type(symbol, wrapper, parent);
                }
                let target = self.source_file_of_module(module);
                let usage = self.emit_syntax_for(reference);
                let target_format = if target.is_some() { self.program.files[target.file as usize].implied_format } else { 0 };
                if namespace_import && target.is_some() && matches!(self.program.options.emit_module_kind(), 102..=199) && usage == 1 && target_format == 99 {
                    let name = self.atom("module.exports");
                    let exported = self.resolve_export_by_name(symbol, name, dont_resolve_alias);
                    if exported != 0 {
                        if !suppress && self.symbol(symbol).flags & (sf::MODULE | sf::VARIABLE) == 0 {
                            let option = utf16("esModuleInterop");
                            self.error(referencing, d::This_module_can_only_be_referenced_with_ECMAScript_imports_Slashexports_by_turning_on_the_0_flag_and_referencing_its_default_export, &[&option]);
                        }
                        let has_signatures = !self.get_signatures_of_structured_type(t, false).is_empty()
                            || !self.get_signatures_of_structured_type(t, true).is_empty();
                        if self.program.options.es_module_interop() && has_signatures {
                            return self.clone_type_as_module_type(exported, t, parent);
                        }
                        return exported;
                    }
                }
                let esm_of_commonjs = target.is_some() && usage == 99 && target_format == 1;
                if self.program.options.es_module_interop() || esm_of_commonjs {
                    let default = self.atom("default");
                    let has_signatures = !self.get_signatures_of_structured_type(t, false).is_empty()
                        || !self.get_signatures_of_structured_type(t, true).is_empty();
                    if has_signatures || self.get_property_of_type(t, default) != 0 || esm_of_commonjs {
                        let module_type = if self.flags(t) & (crate::generated::flags::type_flags::OBJECT | crate::generated::flags::type_flags::UNION | crate::generated::flags::type_flags::INTERSECTION) != 0 {
                            self.synthetic_default_type(t, symbol, module, reference)
                        } else {
                            let parent_symbol = self.symbol(symbol).parent;
                            self.default_property_wrapper(symbol, parent_symbol, 0)
                        };
                        return self.clone_type_as_module_type(symbol, module_type, parent);
                    }
                }
            }
        }
        symbol
    }

    // Declarations.

    pub(crate) fn check_module_declaration(&mut self, node: Node) {
        let body = self.body(node);
        let is_global = self.is_global_scope_augmentation(node);
        if body.is_some() {
            self.check_source_element(body);
            if !is_global {
                self.register_for_unused_identifiers_check(node);
            }
        }
        let ambient = self.node_flags(node) & node_flags::AMBIENT != 0;
        let name = self.name(node);
        if is_global && !ambient {
            self.error(name, d::Augmentations_for_the_global_scope_should_have_declare_modifier_unless_they_appear_in_already_ambient_context, &[]);
        }
        let ambient_module = self.is_ambient_module(node);
        let message = if ambient_module {
            d::An_ambient_module_declaration_is_only_allowed_at_the_top_level_in_a_file
        } else {
            d::A_namespace_declaration_is_only_allowed_at_the_top_level_of_a_namespace_or_module
        };
        if self.check_grammar_module_element_context(node, message) {
            return;
        }
        if !self.check_grammar_modifiers(node) && !ambient && self.kind(name) == k::STRING_LITERAL {
            self.grammar_error_on_node(name, d::Only_ambient_modules_can_use_quoted_names, &[]);
        }
        if self.kind(name) == k::IDENTIFIER {
            self.check_collisions_for_declaration_name(node, name);
            if self.node_flags(node) & (node_flags::NAMESPACE | node_flags::GLOBAL_AUGMENTATION) == 0 {
                // At the `module` keyword, after the modifiers.
                let after = self.elements(node, F::Modifiers).last().map_or(self.pos(node), |&m| self.end(m));
                let start = ferroedit_ts_syntax::chars::skip_trivia(self.source(node), after as usize) as u32;
                let chain = crate::diagnostics::MessageChain::new(
                    d::A_namespace_declaration_should_not_be_declared_using_the_module_keyword_Please_use_the_namespace_keyword_instead,
                    &[],
                );
                self.add_suggestion(crate::diagnostics::Diagnostic::new(Some(node.file as usize), start, 6, chain));
            }
        }
        self.check_exports_on_merged_declarations(node);
        let symbol = self.get_symbol_of_declaration(node);
        let preserve = self.program.options.preserve_const_enums();
        let instantiated = {
            let state = ferroedit_ts_binder::module_instance_state(self.tree(node), node.id);
            state == 1 || preserve && state == 2
        };
        if self.symbol(symbol).flags & sf::VALUE_MODULE != 0 && !ambient && instantiated {
            if self.program.options.erasable_syntax_only {
                self.error(name, d::This_syntax_is_not_allowed_when_erasableSyntaxOnly_is_enabled, &[]);
            }
            if self.program.options.isolated_modules() && !self.is_external_module(node.file) {
                let flag = utf16(if self.program.options.verbatim_module_syntax { "verbatimModuleSyntax" } else { "isolatedModules" });
                self.error(name, d::Namespaces_are_not_allowed_in_global_script_files_when_0_is_enabled_If_this_file_is_not_intended_to_be_a_global_script_set_moduleDetection_to_force_or_add_an_empty_export_statement, &[&flag]);
            }
            let declarations = self.symbol(symbol).declarations.clone();
            if declarations.len() > 1 {
                let first = declarations.iter().copied().find(|&d| {
                    (self.kind(d) == k::CLASS_DECLARATION || self.kind(d) == k::FUNCTION_DECLARATION && !self.node_is_missing(self.body(d)))
                        && self.node_flags(d) & node_flags::AMBIENT == 0
                });
                if let Some(first) = first {
                    if first.file != node.file {
                        self.error(name, d::A_namespace_declaration_cannot_be_in_a_different_file_from_a_class_or_function_with_which_it_is_merged, &[]);
                    } else if self.pos(node) < self.pos(first) {
                        self.error(name, d::A_namespace_declaration_cannot_be_located_prior_to_a_class_or_function_with_which_it_is_merged, &[]);
                    }
                }
            }
            if self.program.options.verbatim_module_syntax && self.kind(self.parent(node)) == k::SOURCE_FILE && self.emit_module_format(node.file) == 1 {
                let modifier = self.elements(node, F::Modifiers).iter().copied().find(|&m| self.kind(m) == k::EXPORT_KEYWORD);
                if let Some(modifier) = modifier {
                    self.error(modifier, d::A_top_level_export_modifier_cannot_be_used_on_value_declarations_in_a_CommonJS_module_when_verbatimModuleSyntax_is_enabled, &[]);
                }
            }
        }
        if ambient_module {
            if self.is_external_module_augmentation(node) {
                let check_body = is_global || self.symbol(symbol).flags & sf::TRANSIENT != 0;
                if check_body && body.is_some() {
                    for statement in self.elements(body, F::Statements) {
                        self.check_module_augmentation_element(statement, is_global);
                    }
                }
            } else if self.is_global_source_file(self.parent(node)) {
                if is_global {
                    self.error(name, d::Augmentations_for_the_global_scope_can_only_be_directly_nested_in_external_modules_or_ambient_module_declarations, &[]);
                } else if crate::program::is_external_module_name_relative(self.text_u16(name)) {
                    self.error(name, d::Ambient_module_declaration_cannot_specify_relative_module_name, &[]);
                }
            } else if is_global {
                self.error(name, d::Augmentations_for_the_global_scope_can_only_be_directly_nested_in_external_modules_or_ambient_module_declarations, &[]);
            } else {
                self.error(name, d::Ambient_modules_cannot_be_nested_in_other_modules_or_namespaces, &[]);
            }
        }
    }

    pub(crate) fn is_external_module_augmentation(&self, node: Node) -> bool {
        let parent = self.parent(node);
        match self.kind(parent) {
            k::SOURCE_FILE => self.is_external_module(parent.file),
            k::MODULE_BLOCK => {
                let outer = self.parent(parent);
                let file = self.parent(outer);
                self.is_ambient_module(outer) && self.kind(file) == k::SOURCE_FILE && !self.is_external_module(file.file)
            }
            _ => false,
        }
    }

    fn check_module_augmentation_element(&mut self, node: Node, is_global: bool) {
        match self.kind(node) {
            k::VARIABLE_STATEMENT => {
                let list = self.child(node, F::DeclarationList);
                for declaration in self.elements(list, F::Declarations) {
                    self.check_module_augmentation_element(declaration, is_global);
                }
            }
            k::EXPORT_ASSIGNMENT | k::EXPORT_DECLARATION => {
                self.grammar_error_on_first_token(node, d::Exports_and_export_assignments_are_not_permitted_in_module_augmentations);
            }
            k::IMPORT_EQUALS_DECLARATION | k::IMPORT_DECLARATION => {
                if self.kind(node) == k::IMPORT_EQUALS_DECLARATION && self.kind(self.child(node, F::ModuleReference)) != k::EXTERNAL_MODULE_REFERENCE {
                    return;
                }
                self.grammar_error_on_first_token(node, d::Imports_are_not_permitted_in_module_augmentations_Consider_moving_them_to_the_enclosing_external_module);
            }
            k::BINDING_ELEMENT | k::VARIABLE_DECLARATION => {
                let name = self.name(node);
                if u::is_binding_pattern(self.tree(name), name.id) {
                    for element in self.elements(name, F::Elements) {
                        self.check_module_augmentation_element(element, is_global);
                    }
                }
            }
            _ => {}
        }
    }

    fn check_grammar_module_element_context(&mut self, node: Node, message: ferroedit_ts_syntax::diagnostic::Message) -> bool {
        let fine = matches!(self.kind(self.parent(node)), k::SOURCE_FILE | k::MODULE_BLOCK | k::MODULE_DECLARATION);
        if !fine {
            self.grammar_error_on_first_token(node, message);
        }
        !fine
    }

    fn external_module_name(&self, node: Node) -> Node {
        match self.kind(node) {
            k::IMPORT_DECLARATION | k::EXPORT_DECLARATION => self.child(node, F::ModuleSpecifier),
            k::IMPORT_EQUALS_DECLARATION => {
                let reference = self.child(node, F::ModuleReference);
                if self.kind(reference) == k::EXTERNAL_MODULE_REFERENCE {
                    self.expression(reference)
                } else {
                    Node::NONE
                }
            }
            _ => Node::NONE,
        }
    }

    fn check_external_import_or_export_declaration(&mut self, node: Node) -> bool {
        let name = self.external_module_name(node);
        if name.is_none() || self.node_is_missing(name) {
            return false;
        }
        if self.kind(name) != k::STRING_LITERAL {
            self.error(name, d::String_literal_expected, &[]);
            return false;
        }
        let parent = self.parent(node);
        let in_ambient_module = self.kind(parent) == k::MODULE_BLOCK && self.is_ambient_module(self.parent(parent));
        if self.kind(parent) != k::SOURCE_FILE && !in_ambient_module {
            let message = if self.kind(node) == k::EXPORT_DECLARATION {
                d::Export_declarations_are_not_permitted_in_a_namespace
            } else {
                d::Import_declarations_in_a_namespace_cannot_reference_a_module
            };
            self.error(name, message, &[]);
            return false;
        }
        if in_ambient_module && crate::program::is_external_module_name_relative(self.text_u16(name)) {
            let outer = self.parent(parent);
            if !self.is_external_module_augmentation(outer) {
                self.error(node, d::Import_or_export_declaration_in_an_ambient_module_declaration_cannot_reference_module_through_relative_module_name, &[]);
                return false;
            }
        }
        if self.kind(node) != k::IMPORT_EQUALS_DECLARATION {
            let attributes = self.child(node, F::Attributes);
            if attributes.is_some() {
                let message = if self.tree(attributes).node(attributes.id).aux == u32::from(k::WITH_KEYWORD) {
                    d::Import_attribute_values_must_be_string_literal_expressions
                } else {
                    d::Import_assertion_values_must_be_string_literal_expressions
                };
                let mut fine = true;
                for attribute in self.elements(attributes, F::Elements) {
                    let value = self.child(attribute, F::Value);
                    if self.kind(value) != k::STRING_LITERAL {
                        fine = false;
                        self.error(value, message, &[]);
                    }
                }
                return fine;
            }
        }
        true
    }

    fn check_module_export_name(&mut self, name: Node, allow_string: bool) {
        if name.is_none() || self.kind(name) != k::STRING_LITERAL {
            return;
        }
        let module_kind = self.program.options.emit_module_kind();
        if !allow_string {
            self.grammar_error_on_node(name, d::Identifier_expected, &[]);
        } else if module_kind == 5 || module_kind == 6 {
            self.grammar_error_on_node(name, d::String_literal_import_and_export_names_are_not_supported_when_the_module_flag_is_set_to_es2015_or_es2020, &[]);
        }
    }

    pub(crate) fn check_alias_symbol(&mut self, node: Node) {
        let symbol = self.get_symbol_of_declaration(node);
        let target = self.resolve_alias(symbol);
        if target == self.unknown_symbol {
            return;
        }
        let export_symbol = self.symbol(symbol).export_symbol;
        let symbol = self.get_merged_symbol(if export_symbol != 0 { export_symbol } else { symbol });
        let target_value = self.get_symbol_flags(target);
        if self.is_in_js_file(node) && target_value & sf::VALUE == 0 && !self.is_type_only_import_or_export_declaration(node) {
            self.report_type_in_js_alias(node, symbol, target);
            return;
        }
        let target_flags = target_value;
        let flags = self.symbol(symbol).flags;
        let excluded = if flags & (sf::VALUE | sf::EXPORT_VALUE) != 0 { sf::VALUE } else { 0 }
            | if flags & sf::TYPE != 0 { sf::TYPE } else { 0 }
            | if flags & sf::NAMESPACE != 0 { sf::NAMESPACE } else { 0 };
        let is_export_specifier = self.kind(node) == k::EXPORT_SPECIFIER;
        let options = &self.program.options;
        let (isolated, verbatim) = (options.isolated_modules(), options.verbatim_module_syntax);
        let flag_name = utf16(if verbatim { "verbatimModuleSyntax" } else { "isolatedModules" });
        if target_flags & excluded != 0 {
            let message = if is_export_specifier {
                d::Export_declaration_conflicts_with_exported_declaration_of_0
            } else {
                d::Import_declaration_conflicts_with_local_declaration_of_0
            };
            let name = self.symbol_to_string(symbol);
            self.error(node, message, &[&name]);
        } else if !is_export_specifier && self.program.options.isolated_modules && flags & (sf::VALUE | sf::EXPORT_VALUE) != 0 {
            let type_only = self.find_ancestor(node, |c, n| c.is_type_only_import_or_export_declaration(n)).is_some();
            if !type_only {
                let name = self.symbol_to_string(symbol);
                self.error(node, d::Import_0_conflicts_with_local_value_so_must_be_declared_with_a_type_only_import_when_isolatedModules_is_enabled, &[&name, &flag_name]);
            }
        }
        let ambient = self.node_flags(node) & node_flags::AMBIENT != 0;
        let type_only_node = self.is_type_only_import_or_export_declaration(node);
        if isolated && !type_only_node && !ambient {
            let alias = self.get_type_only_alias_declaration(symbol, 0);
            let is_type = target_flags & sf::VALUE == 0;
            if is_type || alias.is_some() {
                match self.kind(node) {
                    k::IMPORT_CLAUSE | k::IMPORT_SPECIFIER | k::IMPORT_EQUALS_DECLARATION => {
                        if verbatim {
                            let internal = self.kind(node) == k::IMPORT_EQUALS_DECLARATION
                                && self.kind(self.child(node, F::ModuleReference)) != k::EXTERNAL_MODULE_REFERENCE;
                            let message = if internal {
                                d::An_import_alias_cannot_resolve_to_a_type_or_type_only_declaration_when_verbatimModuleSyntax_is_enabled
                            } else if is_type {
                                d::_0_is_a_type_and_must_be_imported_using_a_type_only_import_when_verbatimModuleSyntax_is_enabled
                            } else {
                                d::_0_resolves_to_a_type_only_declaration_and_must_be_imported_using_a_type_only_import_when_verbatimModuleSyntax_is_enabled
                            };
                            let property = if self.kind(node) == k::IMPORT_SPECIFIER { self.child(node, F::PropertyName) } else { Node::NONE };
                            let written = if property.is_some() { property } else { self.name(node) };
                            let name = self.text_u16(written).to_vec();
                            let index = self.error(node, message, &[&name]);
                            if !is_type {
                                self.add_type_only_declaration_related_info(index, alias, &name);
                            }
                        }
                        if is_type && self.kind(node) == k::IMPORT_EQUALS_DECLARATION && self.has_modifier(node, mf::EXPORT) {
                            self.error(node, d::Cannot_use_export_import_on_a_type_or_type_only_namespace_when_0_is_enabled, &[&flag_name]);
                        }
                    }
                    k::EXPORT_SPECIFIER => {
                        if verbatim || alias.is_none() || alias.file != node.file {
                            let property = self.child(node, F::PropertyName);
                            let written = if property.is_some() { property } else { self.name(node) };
                            let name = self.text_u16(written).to_vec();
                            let index = if is_type {
                                self.error(node, d::Re_exporting_a_type_when_0_is_enabled_requires_using_export_type, &[&flag_name])
                            } else {
                                self.error(node, d::_0_resolves_to_a_type_only_declaration_and_must_be_re_exported_using_a_type_only_re_export_when_1_is_enabled, &[&name, &flag_name])
                            };
                            if !is_type && alias.is_some() {
                                self.add_type_only_declaration_related_info(index, alias, &name);
                            }
                        }
                    }
                    _ => {}
                }
            }
            let commonjs = self.emit_module_format(node.file) == 1;
            if verbatim && self.kind(node) != k::IMPORT_EQUALS_DECLARATION && !self.is_in_js_file(node) && commonjs {
                let name = &self.program.files[node.file as usize].file_name;
                let message = if name.ends_with(".cts") || name.ends_with(".cjs") {
                    d::ECMAScript_imports_and_exports_cannot_be_written_in_a_CommonJS_file_under_verbatimModuleSyntax
                } else {
                    d::ECMAScript_imports_and_exports_cannot_be_written_in_a_CommonJS_file_under_verbatimModuleSyntax_Adjust_the_type_field_in_the_nearest_package_json_to_make_this_file_an_ECMAScript_module_or_adjust_your_verbatimModuleSyntax_module_and_moduleResolution_settings_in_TypeScript
                };
                self.error(node, message, &[]);
            } else if self.program.options.emit_module_kind() == 200
                && !matches!(self.kind(node), k::IMPORT_EQUALS_DECLARATION | k::VARIABLE_DECLARATION)
                && commonjs
            {
                self.error(node, d::ECMAScript_module_syntax_is_not_allowed_in_a_CommonJS_module_when_module_is_set_to_preserve, &[]);
            }
            if verbatim && target_flags & sf::CONST_ENUM != 0 {
                let declaration = self.symbol(target).value_declaration;
                if declaration.is_some() && self.node_flags(declaration) & node_flags::AMBIENT != 0 {
                    self.error(node, d::Cannot_access_ambient_const_enums_when_0_is_enabled, &[&flag_name]);
                }
            }
        }
        if self.kind(node) == k::IMPORT_SPECIFIER {
            let aliased = self.get_symbol_of_declaration(node);
            let found = self.resolve_alias_with_deprecation_check(aliased, node);
            if self.is_deprecated_symbol(found) {
                let declarations = self.symbol(found).declarations.clone();
                if !declarations.is_empty() {
                    let name = self.atoms.get(self.symbol(found).name).to_vec();
                    self.add_deprecated_suggestion(node, &declarations, &name);
                }
            }
        }
    }

    /// The errors for a JavaScript file naming a type in an `import` or `export`.
    fn report_type_in_js_alias(&mut self, node: Node, symbol: SymbolId, target: SymbolId) {
        let specifier = matches!(self.kind(node), k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER);
        let property = if specifier { self.child(node, F::PropertyName) } else { Node::NONE };
        let error_node = if property.is_some() {
            property
        } else {
            let name = self.name(node);
            if name.is_some() { name } else { node }
        };
        if self.kind(node) == k::EXPORT_SPECIFIER {
            let index = self.error(error_node, d::Types_cannot_appear_in_export_declarations_in_JavaScript_files, &[]);
            let file = self.node_symbol(self.source_file_node(node.file));
            if file != 0 && self.symbol(file).exports != 0 {
                let written = if property.is_some() { property } else { self.name(node) };
                let name = self.text(written);
                let exports = self.symbol(file).exports;
                let exported = self.table_get(exports, name);
                if exported == target {
                    let declaration = self.symbol(exported).declarations.iter().copied().find(|&n| matches!(self.kind(n), k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG | k::JS_DOC_ENUM_TAG));
                    if let Some(declaration) = declaration {
                        let name = self.atoms.get(self.symbol(exported).name).to_vec();
                        let related = self.diagnostic_for_node(declaration, d::_0_is_automatically_exported_here, &[&name]);
                        self.diagnostics[index].related.push(related);
                    }
                }
            }
            return;
        }
        let import = self.find_ancestor(node, |c, n| matches!(c.kind(n), k::IMPORT_DECLARATION | k::IMPORT_EQUALS_DECLARATION));
        let module = match import.is_some() {
            true if self.kind(import) == k::IMPORT_DECLARATION => self.child(import, F::ModuleSpecifier),
            true => {
                let reference = self.child(import, F::ModuleReference);
                if self.kind(reference) == k::EXTERNAL_MODULE_REFERENCE { self.expression(reference) } else { Node::NONE }
            }
            false => Node::NONE,
        };
        let module = if module.is_some() { self.text_u16(module).to_vec() } else { utf16("...") };
        let name = if self.kind(error_node) == k::IDENTIFIER {
            self.text_u16(error_node).to_vec()
        } else {
            self.atoms.get(self.symbol(symbol).name).to_vec()
        };
        let annotation = [utf16("import(\""), module, utf16("\")."), name.clone()].concat();
        self.error(error_node, d::_0_is_a_type_and_cannot_be_imported_in_JavaScript_files_Use_1_in_a_JSDoc_type_annotation, &[&name, &annotation]);
    }

    fn check_import_binding(&mut self, node: Node) {
        let name = self.name(node);
        self.check_collisions_for_declaration_name(node, name);
        self.check_alias_symbol(node);
        if self.kind(node) == k::IMPORT_SPECIFIER {
            let property = self.child(node, F::PropertyName);
            self.check_module_export_name(property, true);
            let target = if property.is_some() { property } else { name };
            if self.text_u16(target) == utf16("default").as_slice()
                && self.program.options.es_module_interop()
                && self.emit_module_format(node.file) < 4
            {
                self.check_external_emit_helpers(node, 131072);
            }
        }
    }

    pub(crate) fn check_import_declaration(&mut self, node: Node) {
        if self.check_grammar_module_element_context(node, d::An_import_declaration_can_only_be_used_at_the_top_level_of_a_namespace_or_module) {
            return;
        }
        if !self.check_grammar_modifiers(node) && !self.elements(node, F::Modifiers).is_empty() {
            self.grammar_error_on_first_token(node, d::An_import_declaration_cannot_have_modifiers);
        }
        if self.check_external_import_or_export_declaration(node) {
            let clause = self.child(node, F::ImportClause);
            if clause.is_some() {
                if !self.check_grammar_import_clause(clause) {
                    let name = self.name(clause);
                    if name.is_some() {
                        self.check_import_binding(clause);
                    }
                    let bindings = self.child(clause, F::NamedBindings);
                    if bindings.is_some() {
                        if self.kind(bindings) == k::NAMESPACE_IMPORT {
                            self.check_import_binding(bindings);
                            if self.emit_module_format(node.file) < 4 && self.program.options.es_module_interop() {
                                self.check_external_emit_helpers(node, 65536);
                            }
                        } else {
                            let specifier = self.child(node, F::ModuleSpecifier);
                            if self.resolve_external_module_name(node, specifier, false) != 0 {
                                for element in self.elements(bindings, F::Elements) {
                                    self.check_import_binding(element);
                                }
                            }
                        }
                    }
                }
            } else if self.program.options.no_unchecked_side_effect_imports {
                let specifier = self.child(node, F::ModuleSpecifier);
                self.resolve_external_module_name(node, specifier, false);
            }
        }
        self.check_import_attributes(node);
    }

    /// `markExportAsReferenced` of `export import a = b.c`: an alias that is a value, or that
    /// names nothing, uses the first name of its entity name as a value.
    fn mark_exported_import_alias(&mut self, node: Node) {
        use crate::generated::flags::modifier_flags as mf;
        let reference = self.child(node, F::ModuleReference);
        if self.kind(reference) == k::EXTERNAL_MODULE_REFERENCE
            || !self.has_modifier(node, mf::EXPORT)
            || self.node_flags(node) & node_flags::AMBIENT != 0
        {
            return;
        }
        let symbol = self.get_symbol_of_declaration(node);
        let target = self.resolve_alias(symbol);
        if target != self.unknown_symbol && self.get_symbol_flags(target) & sf::VALUE == 0 {
            return;
        }
        let resolved = self.resolve_symbol(symbol);
        if self.get_symbol_flags(resolved) & sf::VALUE != 0 || resolved == self.unknown_symbol {
            let first = self.get_first_identifier(reference);
            self.get_resolved_symbol(first);
        }
    }

    fn check_grammar_import_clause(&mut self, node: Node) -> bool {
        let bits = self.tree(node).node(node.id).bits;
        if bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY != 0 {
            let name = self.name(node);
            let bindings = self.child(node, F::NamedBindings);
            if name.is_some() && bindings.is_some() {
                return self.grammar_error_on_node(node, d::A_type_only_import_can_specify_a_default_import_or_named_bindings_but_not_both, &[]);
            }
            if bindings.is_some() && self.kind(bindings) == k::NAMED_IMPORTS {
                return self.check_grammar_named_imports_or_exports(bindings);
            }
        } else if self.tree(node).node(node.id).aux == u32::from(k::DEFER_KEYWORD) {
            if self.name(node).is_some() {
                return self.grammar_error_on_node(node, d::Default_imports_are_not_allowed_in_a_deferred_import, &[]);
            }
            let bindings = self.child(node, F::NamedBindings);
            if bindings.is_some() && self.kind(bindings) == k::NAMED_IMPORTS {
                return self.grammar_error_on_node(node, d::Named_imports_are_not_allowed_in_a_deferred_import, &[]);
            }
            let module_kind = self.program.options.emit_module_kind();
            if module_kind != 99 && module_kind != 200 {
                return self.grammar_error_on_node(node, d::Deferred_imports_are_only_supported_when_the_module_flag_is_set_to_esnext_or_preserve, &[]);
            }
        }
        false
    }

    fn check_grammar_named_imports_or_exports(&mut self, node: Node) -> bool {
        for specifier in self.elements(node, F::Elements) {
            if self.tree(specifier).node(specifier.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY != 0 {
                let message = if self.kind(specifier) == k::IMPORT_SPECIFIER {
                    d::The_type_modifier_cannot_be_used_on_a_named_import_when_import_type_is_used_on_its_import_statement
                } else {
                    d::The_type_modifier_cannot_be_used_on_a_named_export_when_export_type_is_used_on_its_export_statement
                };
                return self.grammar_error_on_first_token(specifier, message);
            }
        }
        false
    }

    pub(crate) fn check_import_equals_declaration(&mut self, node: Node) {
        if self.check_grammar_module_element_context(node, d::An_import_declaration_can_only_be_used_at_the_top_level_of_a_namespace_or_module) {
            return;
        }
        self.check_grammar_modifiers(node);
        if self.program.options.erasable_syntax_only && self.node_flags(node) & node_flags::AMBIENT == 0 {
            self.error(node, d::This_syntax_is_not_allowed_when_erasableSyntaxOnly_is_enabled, &[]);
        }
        let reference = self.child(node, F::ModuleReference);
        let internal = self.kind(reference) != k::EXTERNAL_MODULE_REFERENCE;
        if !(internal || self.check_external_import_or_export_declaration(node)) {
            return;
        }
        self.check_import_binding(node);
        self.mark_exported_import_alias(node);
        if internal {
            let symbol = self.get_symbol_of_declaration(node);
            let target = self.resolve_alias(symbol);
            if target != self.unknown_symbol {
                let flags = self.get_symbol_flags(target);
                if flags & sf::VALUE != 0 {
                    let first = self.get_first_identifier(reference);
                    let resolved = self.resolve_entity_name(first, sf::VALUE | sf::NAMESPACE, false, false, Node::NONE);
                    if resolved != 0 && self.symbol(resolved).flags & sf::NAMESPACE == 0 {
                        let text = self.declaration_name_to_string(first);
                        self.error(first, d::Module_0_is_hidden_by_a_local_declaration_with_the_same_name, &[&text]);
                    }
                }
                if flags & sf::TYPE != 0 {
                    let name = self.name(node);
                    self.check_type_name_is_reserved(name, d::Import_name_cannot_be_0);
                }
            }
            if self.tree(node).node(node.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY != 0 {
                self.grammar_error_on_node(node, d::An_import_alias_cannot_use_import_type, &[]);
            }
        } else {
            let module_kind = self.program.options.emit_module_kind();
            let ambient = self.node_flags(node) & node_flags::AMBIENT != 0;
            let type_only = self.tree(node).node(node.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY != 0;
            if (5..=99).contains(&module_kind) && !type_only && !ambient {
                self.grammar_error_on_node(node, d::Import_assignment_cannot_be_used_when_targeting_ECMAScript_modules_Consider_using_import_Asterisk_as_ns_from_mod_import_a_from_mod_import_d_from_mod_or_another_module_format_instead, &[]);
            }
        }
    }

    pub(crate) fn check_export_declaration(&mut self, node: Node) {
        if self.check_grammar_module_element_context(node, d::An_export_declaration_can_only_be_used_at_the_top_level_of_a_namespace_or_module) {
            return;
        }
        if !self.check_grammar_modifiers(node) && self.modifier_flags(node) != 0 {
            self.grammar_error_on_first_token(node, d::An_export_declaration_cannot_have_modifiers);
        }
        let clause = self.child(node, F::ExportClause);
        let type_only = self.tree(node).node(node.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY != 0;
        if type_only && clause.is_some() && self.kind(clause) == k::NAMED_EXPORTS {
            self.check_grammar_named_imports_or_exports(clause);
        }
        let specifier = self.child(node, F::ModuleSpecifier);
        if specifier.is_none() || self.check_external_import_or_export_declaration(node) {
            if clause.is_some() && self.kind(clause) != k::NAMESPACE_EXPORT {
                for element in self.elements(clause, F::Elements) {
                    self.check_export_specifier(element);
                }
                let parent = self.parent(node);
                let in_ambient_module = self.kind(parent) == k::MODULE_BLOCK && self.is_ambient_module(self.parent(parent));
                let in_ambient_namespace = !in_ambient_module
                    && self.kind(parent) == k::MODULE_BLOCK
                    && specifier.is_none()
                    && self.node_flags(node) & node_flags::AMBIENT != 0;
                if self.kind(parent) != k::SOURCE_FILE && !in_ambient_module && !in_ambient_namespace {
                    self.error(node, d::Export_declarations_are_not_permitted_in_a_namespace, &[]);
                }
            } else {
                let module = self.resolve_external_module_name(node, specifier, false);
                if module != 0 && self.has_export_assignment_symbol(module) {
                    let name = self.symbol_to_string(module);
                    self.error(specifier, d::Module_0_uses_export_and_cannot_be_used_with_export_Asterisk, &[&name]);
                } else if clause.is_some() {
                    self.check_alias_symbol(clause);
                    let name = self.name(clause);
                    self.check_module_export_name(name, true);
                }
                if self.emit_module_format(node.file) < 4 {
                    if clause.is_none() {
                        self.check_external_emit_helpers(node, 32768);
                    } else if self.program.options.es_module_interop() {
                        self.check_external_emit_helpers(node, 65536);
                    }
                }
            }
        }
        self.check_import_attributes(node);
    }

    fn check_export_specifier(&mut self, node: Node) {
        self.check_alias_symbol(node);
        let declaration = self.parent(self.parent(node));
        let has_specifier = self.child(declaration, F::ModuleSpecifier).is_some();
        let property = self.child(node, F::PropertyName);
        self.check_module_export_name(property, has_specifier);
        let name = self.name(node);
        self.check_module_export_name(name, true);
        let exported = if property.is_some() { property } else { name };
        if !has_specifier {
            if self.kind(exported) == k::STRING_LITERAL {
                return;
            }
            let text = self.text(exported);
            let symbol = self.resolve_name(exported, text, sf::VALUE | sf::TYPE | sf::NAMESPACE | sf::ALIAS, None, true, false);
            if symbol != 0 {
                let global = symbol == self.undefined_symbol
                    || symbol == self.global_this_symbol
                    || self.symbol(symbol).declarations.first().is_some_and(|&d| {
                        let container = self.declaration_container(d);
                        self.is_global_source_file(container)
                    });
                if global {
                    let text = self.text_u16(exported).to_vec();
                    self.error(exported, d::Cannot_export_0_Only_local_declarations_can_be_exported_from_a_module, &[&text]);
                }
            }
        } else if self.program.options.es_module_interop()
            && self.emit_module_format(node.file) < 4
            && self.text_u16(exported) == utf16("default").as_slice()
        {
            self.check_external_emit_helpers(node, 131072);
        }
    }

    fn declaration_container(&self, node: Node) -> Node {
        let root = u::root_declaration(self.tree(node), node.id);
        let found = self.find_ancestor(self.at(node, root), |c, n| {
            !matches!(
                c.kind(n),
                k::VARIABLE_DECLARATION | k::VARIABLE_DECLARATION_LIST | k::IMPORT_SPECIFIER | k::NAMED_IMPORTS | k::NAMESPACE_IMPORT | k::IMPORT_CLAUSE
            )
        });
        self.parent(found)
    }

    pub(crate) fn check_export_assignment(&mut self, node: Node) {
        let export_equals = self.tree(node).node(node.id).bits & ferroedit_ts_syntax::ast::bits::EXPORT_EQUALS != 0;
        let message = if export_equals {
            d::An_export_assignment_must_be_at_the_top_level_of_a_file_or_module_declaration
        } else {
            d::A_default_export_must_be_at_the_top_level_of_a_file_or_module_declaration
        };
        if self.check_grammar_module_element_context(node, message) {
            return;
        }
        let ambient = self.node_flags(node) & node_flags::AMBIENT != 0;
        if self.program.options.erasable_syntax_only && export_equals && !ambient {
            self.error(node, d::This_syntax_is_not_allowed_when_erasableSyntaxOnly_is_enabled, &[]);
        }
        let parent = self.parent(node);
        let container = if self.kind(parent) == k::SOURCE_FILE { parent } else { self.parent(parent) };
        if self.kind(container) == k::MODULE_DECLARATION && !self.is_ambient_module(container) {
            let message = if export_equals {
                d::An_export_assignment_cannot_be_used_in_a_namespace
            } else {
                d::A_default_export_can_only_be_used_in_an_ECMAScript_style_module
            };
            self.error(node, message, &[]);
            return;
        }
        if !self.check_grammar_modifiers(node) && self.modifier_flags(node) != 0 {
            self.grammar_error_on_first_token(node, d::An_export_assignment_cannot_have_modifiers);
        }
        let expression = self.expression(node);
        let annotation = self.get_effective_type_annotation_node(node);
        if annotation.is_some() {
            let source = self.check_expression_cached(expression, 0);
            let target = self.get_type_from_type_node(annotation);
            self.check_type_assignable_to(source, target, expression, None);
        }
        let (isolated, verbatim) = (self.program.options.isolated_modules(), self.program.options.verbatim_module_syntax);
        let flag_name = utf16(if verbatim { "verbatimModuleSyntax" } else { "isolatedModules" });
        let illegal_default = !export_equals && !ambient && verbatim && self.emit_module_format(node.file) == 1;
        if self.kind(expression) == k::IDENTIFIER {
            let resolved = self.resolve_entity_name(expression, u32::MAX, true, true, node);
            let symbol = self.get_export_symbol_of_value_symbol_if_exported(resolved);
            if symbol != 0 {
                let type_only = self.get_type_only_alias_declaration(symbol, sf::VALUE);
                let name = self.text_u16(expression).to_vec();
                if self.get_symbol_flags(symbol) & sf::VALUE != 0 {
                    self.check_expression_cached(expression, 0);
                    if !illegal_default && !ambient && verbatim && type_only.is_some() {
                        let message = if export_equals {
                            d::An_export_declaration_must_reference_a_real_value_when_verbatimModuleSyntax_is_enabled_but_0_resolves_to_a_type_only_declaration
                        } else {
                            d::An_export_default_must_reference_a_real_value_when_verbatimModuleSyntax_is_enabled_but_0_resolves_to_a_type_only_declaration
                        };
                        self.error(expression, message, &[&name]);
                    }
                } else if !illegal_default && !ambient && verbatim {
                    let message = if export_equals {
                        d::An_export_declaration_must_reference_a_value_when_verbatimModuleSyntax_is_enabled_but_0_only_refers_to_a_type
                    } else {
                        d::An_export_default_must_reference_a_value_when_verbatimModuleSyntax_is_enabled_but_0_only_refers_to_a_type
                    };
                    self.error(expression, message, &[&name]);
                }
                if !illegal_default && !ambient && isolated && self.symbol(symbol).flags & sf::VALUE == 0 {
                    let non_local = self.get_symbol_flags_excluding(symbol, false, true);
                    let elsewhere = type_only.is_none() || type_only.file != node.file;
                    if self.symbol(symbol).flags & sf::ALIAS != 0 && non_local & sf::TYPE != 0 && non_local & sf::VALUE == 0 && elsewhere {
                        let message = if export_equals {
                            d::_0_resolves_to_a_type_and_must_be_marked_type_only_in_this_file_before_re_exporting_when_1_is_enabled_Consider_using_import_type_where_0_is_imported
                        } else {
                            d::_0_resolves_to_a_type_and_must_be_marked_type_only_in_this_file_before_re_exporting_when_1_is_enabled_Consider_using_export_type_0_as_default
                        };
                        self.error(expression, message, &[&name, &flag_name]);
                    } else if type_only.is_some() && type_only.file != node.file {
                        let message = if export_equals {
                            d::_0_resolves_to_a_type_only_declaration_and_must_be_marked_type_only_in_this_file_before_re_exporting_when_1_is_enabled_Consider_using_import_type_where_0_is_imported
                        } else {
                            d::_0_resolves_to_a_type_only_declaration_and_must_be_marked_type_only_in_this_file_before_re_exporting_when_1_is_enabled_Consider_using_export_type_0_as_default
                        };
                        let index = self.error(expression, message, &[&name, &flag_name]);
                        self.add_type_only_declaration_related_info(index, type_only, &name);
                    }
                }
            } else {
                self.check_expression_cached(expression, 0);
            }
        } else {
            self.check_expression_cached(expression, 0);
        }
        if illegal_default {
            let name = &self.program.files[node.file as usize].file_name;
            let message = if name.ends_with(".cts") || name.ends_with(".cjs") {
                d::ECMAScript_imports_and_exports_cannot_be_written_in_a_CommonJS_file_under_verbatimModuleSyntax
            } else {
                d::ECMAScript_imports_and_exports_cannot_be_written_in_a_CommonJS_file_under_verbatimModuleSyntax_Adjust_the_type_field_in_the_nearest_package_json_to_make_this_file_an_ECMAScript_module_or_adjust_your_verbatimModuleSyntax_module_and_moduleResolution_settings_in_TypeScript
            };
            self.error(node, message, &[]);
        }
        self.check_external_module_exports(container);
        if ambient && !u::is_entity_name_expression(self.tree(expression), expression.id) {
            self.grammar_error_on_node(expression, d::The_expression_of_an_export_assignment_must_be_an_identifier_or_qualified_name_in_an_ambient_context, &[]);
        }
        if export_equals {
            let module_kind = self.program.options.emit_module_kind();
            let format = self.program.files[node.file as usize].implied_format;
            if module_kind >= 5 && module_kind != 200 && (ambient && format == 99 || !ambient && format != 1) {
                self.grammar_error_on_node(node, d::Export_assignment_cannot_be_used_when_targeting_ECMAScript_modules_Consider_using_export_default_or_another_module_format_instead, &[]);
            } else if module_kind == 4 && !ambient {
                self.grammar_error_on_node(node, d::Export_assignment_is_not_supported_when_module_flag_is_system, &[]);
            }
        }
    }

    pub(crate) fn check_external_module_exports(&mut self, node: Node) {
        let module = self.get_symbol_of_declaration(node);
        if self.links(module).exports_checked {
            return;
        }
        let exports = self.symbol(module).exports;
        let export_equals = if exports != 0 { self.table_get(exports, self.names.export_equals) } else { 0 };
        if export_equals != 0 && self.table_entries(exports).iter().any(|&(name, _)| name != self.names.export_equals) {
            let mut declaration = self.get_declaration_of_alias_symbol(export_equals);
            if declaration.is_none() {
                declaration = self.symbol(export_equals).value_declaration;
            }
            if declaration.is_some() && !self.is_top_level_in_external_module_augmentation(declaration) && !self.is_in_js_file(declaration) {
                self.error(declaration, d::An_export_assignment_cannot_be_used_in_a_module_with_other_exported_elements, &[]);
            }
        }
        let resolved = self.get_exports_of_module(module);
        for (name, symbol) in self.table_entries(resolved) {
            if name == self.names.export_star {
                continue;
            }
            let flags = self.symbol(symbol).flags;
            if flags & (sf::NAMESPACE | sf::ENUM) != 0 {
                continue;
            }
            let declarations = self.symbol(symbol).declarations.clone();
            let count = declarations
                .iter()
                .filter(|&&d| self.is_not_overload_and_not_accessor(d) && self.kind(d) != k::INTERFACE_DECLARATION)
                .count();
            if flags & sf::TYPE_ALIAS != 0 && count <= 2 {
                continue;
            }
            if count > 1 {
                let text = self.atoms.get(name).to_vec();
                for declaration in declarations {
                    if self.is_not_overload(declaration) {
                        self.error(declaration, d::Cannot_redeclare_exported_variable_0, &[&text]);
                    }
                }
            }
        }
        self.links_mut(module).exports_checked = true;
    }

    fn is_top_level_in_external_module_augmentation(&self, node: Node) -> bool {
        let parent = self.parent(node);
        self.kind(parent) == k::MODULE_BLOCK && self.is_external_module_augmentation(self.parent(parent))
    }

    fn is_not_overload(&self, node: Node) -> bool {
        !matches!(self.kind(node), k::FUNCTION_DECLARATION | k::METHOD_DECLARATION) || self.body(node).is_some()
    }

    fn is_not_overload_and_not_accessor(&self, node: Node) -> bool {
        self.is_not_overload(node) && !matches!(self.kind(node), k::GET_ACCESSOR | k::SET_ACCESSOR)
    }
}
