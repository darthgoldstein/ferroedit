//! `getCodeFixesAtPosition`: the quick fixes of TypeScript's `services/codefixes`, and the parts
//! of its `textChanges` tracker they use. Fixes not ported answer nothing.

use ferroedit_ts_services::cst::Cst;
use ferroedit_ts_services::formatting::{format_selection, Settings};
use ferroedit_ts_syntax::ast::Tree;
use ferroedit_ts_syntax::ast::flags as node_flags;
use ferroedit_ts_syntax::chars::{self, is_line_break, skip_trivia_ex};
use ferroedit_ts_syntax::diagnostic::Message;
use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::parse_source_file;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::parser::{ModuleDetection, ParseOptions};
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::diagnostics::{flatten, MessageChain};
use crate::generated::flags::{symbol_flags as sf, type_flags as tf};

/// A `TextChange`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextChange {
    pub start: u32,
    pub length: u32,
    pub new_text: Vec<u16>,
}

/// A `FileTextChanges`.
#[derive(Debug, Clone)]
pub struct FileTextChanges {
    pub file_name: String,
    pub changes: Vec<TextChange>,
}

/// A `CodeFixAction`, as far as Monaco reads it.
#[derive(Debug, Clone)]
pub struct CodeFix {
    pub fix_name: &'static str,
    pub description: Vec<u16>,
    pub changes: Vec<FileTextChanges>,
    /// A package to install, asked for from a file: the file and the package.
    pub install: Option<(String, &'static str)>,
}

/// What `ChangeTracker` collects: ranges to replace and declarations to delete.
#[derive(Default)]
pub(crate) struct Tracker {
    pub(crate) changes: Vec<(u32, u32, u32, Vec<u16>)>,
    /// The changes whose text is a node the printer writes, which is formatted in place.
    printed: Vec<usize>,
    deleted: Vec<Deleted>,
}

#[derive(Clone, Copy)]
enum Deleted {
    Node(Node),
    TypeParameters(Node),
}

impl Tracker {
    /// `delete`: a declaration goes with what only it keeps.
    pub(crate) fn delete(&mut self, n: Node) {
        self.deleted.push(Deleted::Node(n));
    }
}

/// A token of the file, with the written node it is or is part of.
#[derive(Clone, Copy)]
pub(crate) struct Token {
    /// The token itself when it is a written node, else the node it is part of.
    pub(crate) node: Node,
    pub(crate) written: bool,
    pub(crate) kind: u16,
    pub(crate) start: u32,
    pub(crate) end: u32,
}

/// One file as the fixes read it.
pub(crate) struct Fixes<'a> {
    pub(crate) file: u32,
    /// The file the error is in, where `file` is one a fix reaches into from there.
    pub(crate) origin: u32,
    pub(crate) text: &'a [u16],
    pub(crate) tree: Tree,
    written: usize,
    pub(crate) options: Settings,
}

/// The errors the import fix answers.
const IMPORT_CODES: &[Message] = &[
    d::Cannot_find_name_0,
    d::Cannot_find_name_0_Did_you_mean_1,
    d::Cannot_find_name_0_Did_you_mean_the_instance_member_this_0,
    d::Cannot_find_name_0_Did_you_mean_the_static_member_1_0,
    d::Cannot_find_namespace_0,
    d::_0_refers_to_a_UMD_global_but_the_current_file_is_a_module_Consider_adding_an_import_instead,
    d::_0_only_refers_to_a_type_but_is_being_used_as_a_value_here,
    d::No_value_exists_in_scope_for_the_shorthand_property_0_Either_declare_one_or_provide_an_initializer,
    d::_0_cannot_be_used_as_a_value_because_it_was_imported_using_import_type,
    d::Cannot_find_name_0_Do_you_need_to_install_type_definitions_for_jQuery_Try_npm_i_save_dev_types_Slashjquery,
    d::Cannot_find_name_0_Do_you_need_to_change_your_target_library_Try_changing_the_lib_compiler_option_to_1_or_later,
    d::Cannot_find_name_0_Do_you_need_to_change_your_target_library_Try_changing_the_lib_compiler_option_to_include_dom,
    d::Cannot_find_name_0_Do_you_need_to_install_type_definitions_for_a_test_runner_Try_npm_i_save_dev_types_Slashjest_or_npm_i_save_dev_types_Slashmocha_and_then_add_jest_or_mocha_to_the_types_field_in_your_tsconfig,
    d::Cannot_find_name_0_Did_you_mean_to_write_this_in_an_async_function,
    d::Cannot_find_name_0_Do_you_need_to_install_type_definitions_for_jQuery_Try_npm_i_save_dev_types_Slashjquery_and_then_add_jquery_to_the_types_field_in_your_tsconfig,
    d::Cannot_find_name_0_Do_you_need_to_install_type_definitions_for_a_test_runner_Try_npm_i_save_dev_types_Slashjest_or_npm_i_save_dev_types_Slashmocha,
    d::Cannot_find_name_0_Do_you_need_to_install_type_definitions_for_node_Try_npm_i_save_dev_types_Slashnode,
    d::Cannot_find_name_0_Do_you_need_to_install_type_definitions_for_node_Try_npm_i_save_dev_types_Slashnode_and_then_add_node_to_the_types_field_in_your_tsconfig,
    d::Cannot_find_namespace_0_Did_you_mean_1,
    d::Cannot_extend_an_interface_0_Did_you_mean_implements,
    d::This_JSX_tag_requires_0_to_be_in_scope_but_it_could_not_be_found,
];

/// The errors of `isolatedDeclarations` that a type annotation or a variable answers.
const ISOLATED_CODES: &[Message] = &[
    d::Function_must_have_an_explicit_return_type_annotation_with_isolatedDeclarations,
    d::Method_must_have_an_explicit_return_type_annotation_with_isolatedDeclarations,
    d::At_least_one_accessor_must_have_an_explicit_type_annotation_with_isolatedDeclarations,
    d::Variable_must_have_an_explicit_type_annotation_with_isolatedDeclarations,
    d::Parameter_must_have_an_explicit_type_annotation_with_isolatedDeclarations,
    d::Property_must_have_an_explicit_type_annotation_with_isolatedDeclarations,
    d::Expression_type_can_t_be_inferred_with_isolatedDeclarations,
    d::Binding_elements_can_t_be_exported_directly_with_isolatedDeclarations,
    d::Computed_property_names_on_class_or_object_literals_cannot_be_inferred_with_isolatedDeclarations,
    d::Computed_properties_must_be_number_or_string_literals_variables_or_dotted_expressions_with_isolatedDeclarations,
    d::Enum_member_initializers_must_be_computable_without_references_to_external_symbols_with_isolatedDeclarations,
    d::Extends_clause_can_t_contain_an_expression_with_isolatedDeclarations,
    d::Objects_that_contain_shorthand_properties_can_t_be_inferred_with_isolatedDeclarations,
    d::Objects_that_contain_spread_assignments_can_t_be_inferred_with_isolatedDeclarations,
    d::Arrays_with_spread_elements_can_t_inferred_with_isolatedDeclarations,
    d::Default_exports_can_t_be_inferred_with_isolatedDeclarations,
    d::Only_const_arrays_can_be_inferred_with_isolatedDeclarations,
    d::Assigning_properties_to_functions_without_declaring_them_is_not_supported_with_isolatedDeclarations_Add_an_explicit_declaration_for_the_properties_assigned_to_this_function,
    d::Declaration_emit_for_this_parameter_requires_implicitly_adding_undefined_to_its_type_This_is_not_supported_with_isolatedDeclarations,
    d::Type_containing_private_name_0_can_t_be_used_with_isolatedDeclarations,
    d::Add_satisfies_and_a_type_assertion_to_this_expression_satisfies_T_as_T_to_make_the_type_explicit,
];

/// The errors a missing `await` can be behind.
const AWAIT_CODES: &[Message] = &[
    d::An_arithmetic_operand_must_be_of_type_any_number_bigint_or_an_enum_type,
    d::The_left_hand_side_of_an_arithmetic_operation_must_be_of_type_any_number_bigint_or_an_enum_type,
    d::The_right_hand_side_of_an_arithmetic_operation_must_be_of_type_any_number_bigint_or_an_enum_type,
    d::Operator_0_cannot_be_applied_to_type_1,
    d::Operator_0_cannot_be_applied_to_types_1_and_2,
    d::This_comparison_appears_to_be_unintentional_because_the_types_0_and_1_have_no_overlap,
    d::This_condition_will_always_return_true_since_this_0_is_always_defined,
    d::Type_0_is_not_an_array_type,
    d::Type_0_is_not_an_array_type_or_a_string_type,
    d::Type_0_can_only_be_iterated_through_when_using_the_downlevelIteration_flag_or_with_a_target_of_es2015_or_higher,
    d::Type_0_is_not_an_array_type_or_a_string_type_or_does_not_have_a_Symbol_iterator_method_that_returns_an_iterator,
    d::Type_0_is_not_an_array_type_or_does_not_have_a_Symbol_iterator_method_that_returns_an_iterator,
    d::Type_0_must_have_a_Symbol_iterator_method_that_returns_an_iterator,
    d::Type_0_must_have_a_Symbol_asyncIterator_method_that_returns_an_async_iterator,
    d::Argument_of_type_0_is_not_assignable_to_parameter_of_type_1,
    d::Property_0_does_not_exist_on_type_1,
    d::This_expression_is_not_callable,
    d::This_expression_is_not_constructable,
];

pub(crate) fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub(crate) fn description(message: Message, args: &[&[u16]]) -> Vec<u16> {
    flatten(&MessageChain::new(message, args))
}

impl<'p> Checker<'p> {
    /// What a fix that writes into `file` works with.
    pub(crate) fn fix_context(&self, file: u32, options: &Settings) -> Fixes<'p> {
        let program = self.program;
        let source = &program.files[file as usize];
        Fixes { file, origin: file, text: &source.text, tree: (*source.tree).clone(), written: source.tree.nodes.len(), options: options.clone() }
    }

    /// `getCodeFixesAtPosition` for the diagnostics with `codes` from `start` to `end`.
    pub fn code_fixes(&mut self, file: usize, start: u32, end: u32, codes: &[u32], options: &Settings) -> Vec<CodeFix> {
        self.semantic_diagnostics(file);
        let mut fixes = self.fix_context(file as u32, options);
        let mut out = Vec::new();
        let mut seen = Vec::new();
        for &code in codes {
            if seen.contains(&code) {
                continue;
            }
            seen.push(code);
            self.fixes_for(&mut fixes, code, start, end - start, &mut out);
        }
        out
    }

    /// The registered fixes of a diagnostic code, in the order TypeScript registers them.
    fn fixes_for(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32, length: u32, out: &mut Vec<CodeFix>) {
        let is = |messages: &[Message]| messages.iter().any(|m| m.code == code);
        if is(&[d::Conversion_of_type_0_to_type_1_may_be_a_mistake_because_neither_type_sufficiently_overlaps_with_the_other_If_this_was_intentional_convert_the_expression_to_unknown_first]) {
            self.fix_convert_to_unknown(fixes, start, out);
        }
        if is(AWAIT_CODES) {
            self.fix_add_missing_await(fixes, code, start, length, out);
        }
        if is(&[d::Cannot_find_name_0, d::No_value_exists_in_scope_for_the_shorthand_property_0_Either_declare_one_or_provide_an_initializer]) {
            self.fix_add_missing_const(fixes, start, out);
        }
        if is(&[d::Property_0_will_overwrite_the_base_property_in_1_If_this_is_intentional_add_an_initializer_Otherwise_add_a_declare_modifier_or_remove_the_redundant_declaration]) {
            self.fix_add_declare(fixes, start, out);
        }
        if is(&[d::_0_accepts_too_few_arguments_to_be_used_as_a_decorator_here_Did_you_mean_to_call_it_first_and_write_0]) {
            self.fix_call_decorator(fixes, start, out);
        }
        if is(&[d::Parameter_has_a_name_but_no_type_Did_you_mean_0_Colon_1]) {
            self.fix_nameless_parameter(fixes, start, out);
        }
        if is(&[d::Cannot_access_0_1_because_0_is_a_type_but_not_a_namespace_Did_you_mean_to_retrieve_the_type_of_the_property_1_in_0_with_0_1]) {
            self.fix_indexed_access_type(fixes, start, out);
        }
        if is(&[d::_0_only_refers_to_a_type_but_is_being_used_as_a_value_here_Did_you_mean_to_use_1_in_0]) {
            self.fix_mapped_type(fixes, start, out);
        }
        if is(IMPORT_CODES) {
            self.fix_import(fixes, code, start, out);
        }
        if is(ISOLATED_CODES) {
            self.fix_isolated_annotation(fixes, start, length, out);
        }
        if is(&[
            d::This_member_cannot_have_an_override_modifier_because_it_is_not_declared_in_the_base_class_0,
            d::This_member_cannot_have_an_override_modifier_because_its_containing_class_0_does_not_extend_another_class,
            d::This_member_must_have_an_override_modifier_because_it_overrides_an_abstract_method_that_is_declared_in_the_base_class_0,
            d::This_member_must_have_an_override_modifier_because_it_overrides_a_member_in_the_base_class_0,
            d::This_member_must_have_a_JSDoc_comment_with_an_override_tag_because_it_overrides_a_member_in_the_base_class_0,
            d::This_parameter_property_must_have_a_JSDoc_comment_with_an_override_tag_because_it_overrides_a_member_in_the_base_class_0,
            d::This_parameter_property_must_have_an_override_modifier_because_it_overrides_a_member_in_base_class_0,
            d::This_member_cannot_have_a_JSDoc_comment_with_an_override_tag_because_it_is_not_declared_in_the_base_class_0,
            d::This_member_cannot_have_a_JSDoc_comment_with_an_override_tag_because_its_containing_class_0_does_not_extend_another_class,
        ]) {
            self.fix_override_modifier(fixes, code, start, out);
        }
        if is(&[d::File_is_a_CommonJS_module_it_may_be_converted_to_an_ES_module]) {
            self.fix_convert_to_es_module(fixes, out);
        }
        if is(&[
            d::_0_is_defined_as_an_accessor_in_class_1_but_is_overridden_here_in_2_as_an_instance_property,
            d::_0_is_defined_as_a_property_in_class_1_but_is_overridden_here_in_2_as_an_accessor,
        ]) {
            self.fix_property_override_accessor(fixes, code, start, out);
        }
        if is(&[
            d::Type_only_import_of_an_ECMAScript_module_from_a_CommonJS_module_must_have_a_resolution_mode_attribute,
            d::Type_import_of_an_ECMAScript_module_from_a_CommonJS_module_must_have_a_resolution_mode_attribute,
        ]) {
            self.fix_resolution_mode(fixes, start, out);
        }
        if is(&[d::Argument_of_type_0_is_not_assignable_to_parameter_of_type_1, d::Type_0_is_not_assignable_to_type_1, d::Type_0_is_not_comparable_to_type_1]) {
            self.fix_missing_async(fixes, code, start, length, out);
        }
        if is(&[d::super_must_be_called_before_accessing_this_in_the_constructor_of_a_derived_class]) {
            self.fix_super_first(fixes, start, out);
        }
        if is(&[d::An_index_signature_parameter_type_cannot_be_a_literal_type_or_generic_type_Consider_using_a_mapped_object_type_instead]) {
            self.fix_mapped_object_type(fixes, start, out);
        }
        if is(&[d::Cannot_find_module_0_or_its_corresponding_type_declarations]) {
            self.fix_cannot_find_module(fixes, start, out);
        }
        if is(&[d::A_type_referenced_in_a_decorated_signature_must_be_imported_with_import_type_or_a_namespace_import_when_isolatedModules_and_emitDecoratorMetadata_are_enabled]) {
            self.fix_decorator_metadata(fixes, start, out);
        }
        if is(&[d::This_may_be_converted_to_an_async_function]) {
            self.fix_convert_to_async_function(fixes, start, out);
        }
        if is(&[d::This_constructor_function_may_be_converted_to_a_class_declaration]) {
            self.fix_convert_to_class(fixes, start, out);
        }
        if is(&[d::JSDoc_param_tag_has_name_0_but_there_is_no_parameter_with_that_name]) {
            self.fix_unmatched_parameter(fixes, start, out);
        }
        if is(&[d::Property_0_comes_from_an_index_signature_so_it_must_be_accessed_with_0]) {
            self.fix_index_signature_access(fixes, start, out);
        }
        if is(&[
            d::A_labeled_tuple_element_is_declared_as_optional_with_a_question_mark_after_the_name_and_before_the_colon_rather_than_after_the_type,
            d::A_labeled_tuple_element_is_declared_as_rest_with_a_before_the_name_rather_than_before_the_type,
        ]) {
            self.fix_named_tuple(fixes, start, out);
        }
        if is(&[
            d::Property_0_does_not_exist_on_type_1_Did_you_mean_2,
            d::Property_0_may_not_exist_on_type_1_Did_you_mean_2,
            d::Cannot_find_name_0_Did_you_mean_1,
            d::Could_not_find_name_0_Did_you_mean_1,
            d::Cannot_find_namespace_0_Did_you_mean_1,
            d::Cannot_find_name_0_Did_you_mean_the_instance_member_this_0,
            d::Cannot_find_name_0_Did_you_mean_the_static_member_1_0,
            d::_0_has_no_exported_member_named_1_Did_you_mean_2,
            d::This_member_cannot_have_an_override_modifier_because_it_is_not_declared_in_the_base_class_0_Did_you_mean_1,
            d::No_overload_matches_this_call,
            d::Type_0_is_not_assignable_to_type_1,
        ]) {
            self.fix_spelling(fixes, code, start, out);
        }
        if is(&[
            d::A_function_whose_declared_type_is_neither_undefined_void_nor_any_must_return_a_value,
            d::Type_0_is_not_assignable_to_type_1,
            d::Argument_of_type_0_is_not_assignable_to_parameter_of_type_1,
        ]) {
            self.fix_return_value(fixes, code, start, out);
        }
        if is(&[
            d::Property_0_does_not_exist_on_type_1,
            d::Property_0_does_not_exist_on_type_1_Did_you_mean_2,
            d::Property_0_is_missing_in_type_1_but_required_in_type_2,
            d::Type_0_is_missing_the_following_properties_from_type_1_Colon_2,
            d::Type_0_is_missing_the_following_properties_from_type_1_Colon_2_and_3_more,
            d::Argument_of_type_0_is_not_assignable_to_parameter_of_type_1,
            d::Cannot_find_name_0,
            d::Type_0_does_not_satisfy_the_expected_type_1,
        ]) {
            self.fix_missing_member(fixes, code, start, out);
        }
        if is(&[d::Expected_0_arguments_but_got_1]) {
            self.fix_missing_parameters(fixes, start, out);
        }
        if is(&[d::JSDoc_types_may_be_moved_to_TypeScript_types]) {
            self.fix_annotate_from_jsdoc(fixes, start, out);
        }
        if is(&[d::require_call_may_be_converted_to_an_import]) {
            self.fix_require_in_ts(fixes, start, out);
        }
        if is(&[d::JSDoc_typedef_may_be_converted_to_TypeScript_type]) {
            self.fix_convert_typedef(fixes, start, out);
        }
        if is(&[
            d::Type_0_is_not_assignable_to_type_1_with_exactOptionalPropertyTypes_Colon_true_Consider_adding_undefined_to_the_type_of_the_target,
            d::Type_0_is_not_assignable_to_type_1_with_exactOptionalPropertyTypes_Colon_true_Consider_adding_undefined_to_the_types_of_the_target_s_properties,
            d::Argument_of_type_0_is_not_assignable_to_parameter_of_type_1_with_exactOptionalPropertyTypes_Colon_true_Consider_adding_undefined_to_the_types_of_the_target_s_properties,
        ]) {
            self.fix_optional_undefined(fixes, start, length, out);
        }
        if let Some(implements) = super::class_fixes::answers(code) {
            self.fix_class_members(fixes, start, implements, out);
        }
        if is(&[
            d::This_expression_is_not_callable,
            d::This_expression_is_not_constructable,
            d::Argument_of_type_0_is_not_assignable_to_parameter_of_type_1,
            d::Type_0_does_not_satisfy_the_constraint_1,
            d::Type_0_is_not_assignable_to_type_1,
            d::Type_0_is_not_assignable_to_type_1_Two_different_types_with_this_name_exist_but_they_are_unrelated,
            d::Type_predicate_0_is_not_assignable_to_1,
            d::Property_0_of_type_1_is_not_assignable_to_2_index_type_3,
            d::_0_index_type_1_is_not_assignable_to_2_index_type_3,
            d::Property_0_in_type_1_is_not_assignable_to_the_same_property_in_base_type_2,
            d::Property_0_in_type_1_is_not_assignable_to_type_2,
            d::Property_0_of_JSX_spread_attribute_is_not_assignable_to_target_property,
            d::The_this_context_of_type_0_is_not_assignable_to_method_s_this_of_type_1,
        ]) {
            self.fix_invalid_import(fixes, code, start, length, out);
        }
        if super::misc_fixes::answers(code) {
            self.fix_misc(fixes, code, start, length, out);
        }
        if is(&[d::this_implicitly_has_type_any_because_it_does_not_have_a_type_annotation]) {
            self.fix_implicit_this(fixes, start, out);
        }
        if super::infer_fixes::infers(code) {
            self.fix_infer_from_usage(fixes, code, start, out);
        }
        if is(&[d::Value_of_type_0_is_not_callable_Did_you_mean_to_include_new]) {
            self.fix_missing_new(fixes, start, length, out);
        }
        if is(&[d::This_condition_will_always_return_0]) {
            self.fix_nan_equality(fixes, start, length, out);
        }
        if is(&[d::Cannot_extend_an_interface_0_Did_you_mean_implements]) {
            self.fix_extends_interface(fixes, start, out);
        }
        if is(&[d::Did_you_mean_to_use_a_Colon_An_can_only_follow_a_property_name_when_the_containing_object_literal_is_part_of_a_destructuring_pattern]) {
            self.fix_property_assignment(fixes, start, out);
        }
        if is(&[
            d::Cannot_find_name_0_Did_you_mean_the_instance_member_this_0,
            d::Private_identifiers_are_only_allowed_in_class_bodies_and_may_only_be_used_as_part_of_a_class_member_declaration_property_access_or_on_the_left_hand_side_of_an_in_expression,
            d::Cannot_find_name_0_Did_you_mean_the_static_member_1_0,
        ]) {
            self.fix_forgotten_this(fixes, code, start, out);
        }
        if is(&[
            d::_0_is_declared_but_its_value_is_never_read,
            d::_0_is_declared_but_never_used,
            d::Property_0_is_declared_but_its_value_is_never_read,
            d::All_imports_in_import_declaration_are_unused,
            d::All_destructured_elements_are_unused,
            d::All_variables_are_unused,
            d::All_type_parameters_are_unused,
        ]) {
            self.fix_unused_identifier(fixes, code, start, out);
        }
        if is(&[d::Unreachable_code_detected]) {
            self.fix_unreachable_code(fixes, start, length, out);
        }
        if is(&[d::Unused_label]) {
            self.fix_unused_label(fixes, start, out);
        }
        if is(&[d::This_condition_will_always_return_true_since_this_function_is_always_defined_Did_you_mean_to_call_it_instead]) {
            self.fix_missing_call_parentheses(fixes, start, out);
        }
        if is(&[
            d::await_expressions_are_only_allowed_within_async_functions_and_at_the_top_levels_of_modules,
            d::await_using_statements_are_only_allowed_within_async_functions_and_at_the_top_levels_of_modules,
            d::for_await_loops_are_only_allowed_within_async_functions_and_at_the_top_levels_of_modules,
            d::Cannot_find_name_0_Did_you_mean_to_write_this_in_an_async_function,
        ]) {
            self.fix_await_in_sync_function(fixes, start, out);
        }
        if crate::generated::error_codes::ERROR_CODES.binary_search(&code).is_ok() {
            self.fix_disable_js(fixes, start, out);
        }
        if is(&[d::Property_0_has_no_initializer_and_is_not_definitely_assigned_in_the_constructor]) {
            self.fix_class_initialization(fixes, start, out);
        }
        if is(&[d::Numeric_literals_with_absolute_values_equal_to_2_53_or_greater_are_too_large_to_be_represented_accurately_as_integers]) {
            self.fix_bigint_literal(fixes, start, out);
        }
        if is(&[d::Module_0_does_not_refer_to_a_type_but_is_used_as_a_type_here_Did_you_mean_typeof_import_0]) {
            self.fix_missing_typeof(fixes, start, out);
        }
        if is(&[d::Expression_must_be_enclosed_in_parentheses_to_be_used_as_a_decorator]) {
            self.fix_wrap_decorator(fixes, start, out);
        }
        if is(&[d::This_expression_is_not_callable_because_it_is_a_get_accessor_Did_you_mean_to_use_it_without]) {
            self.fix_accidental_call_parentheses(fixes, start, out);
        }
        if is(&[d::await_has_no_effect_on_the_type_of_this_expression]) {
            self.fix_unnecessary_await(fixes, start, out);
        }
        if is(&[d::Cannot_assign_to_0_because_it_is_a_constant]) {
            self.fix_const_to_let(fixes, start, out);
        }
        if is(&[d::_0_expected]) {
            self.fix_expected_comma(fixes, start, out);
        }
    }

    // ---- missing await and async -------------------------------------------------------------

    /// `getFixableErrorSpanExpression`, when the error is a missing `await` inside a function.
    fn await_error_expression(&mut self, fixes: &mut Fixes, code: u32, start: u32, length: u32) -> Node {
        let file = fixes.file as usize;
        let missing = self.semantic_diagnostics(file).into_iter().any(|x| {
            x.start == start && x.length == length && x.message.code == code
                && x.related.iter().any(|r| r.message.code == d::Did_you_forget_to_use_await.code)
        });
        if !missing {
            return Node::NONE;
        }
        let token = self.token_for(fixes, start);
        let mut node = token.node;
        while node.is_some() {
            if self.fix_start(node) < start || self.end(node) > start + length {
                return Node::NONE;
            }
            if u::is_expression_kind(self.kind(node)) && self.fix_start(node) == start && self.end(node) == start + length {
                break;
            }
            node = self.parent(node);
        }
        if node.is_some() && self.is_inside_awaitable_body(node) {
            node
        } else {
            Node::NONE
        }
    }

    fn is_inside_awaitable_body(&self, node: Node) -> bool {
        if self.node_flags(node) & node_flags::AWAIT_CONTEXT != 0 {
            return true;
        }
        let mut current = node;
        while current.is_some() {
            let parent = self.parent(current);
            if parent.is_some() && self.kind(parent) == k::ARROW_FUNCTION && self.body(parent) == current {
                return true;
            }
            if self.kind(current) == k::BLOCK
                && matches!(self.kind(parent), k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::METHOD_DECLARATION)
            {
                return true;
            }
            current = parent;
        }
        false
    }

    fn is_async_iterable(&mut self, expression: Node) -> bool {
        let t = self.get_type_of_node(expression);
        let t = self.get_iteration_types_of_iterable(t, super::iteration::iteration_use::ALLOWS_ASYNC_ITERABLES, Node::NONE);
        t.is_some()
    }

    /// `createAwaitExpression` of an expression of the file, as the printer writes it.
    fn awaited_text(&self, expression: Node) -> Vec<u16> {
        let parens = matches!(
            self.kind(expression),
            k::BINARY_EXPRESSION | k::CONDITIONAL_EXPRESSION | k::ARROW_FUNCTION | k::YIELD_EXPRESSION | k::AS_EXPRESSION | k::SATISFIES_EXPRESSION
        );
        let mut out = units(if parens { "await (" } else { "await " });
        out.extend(self.node_text(expression));
        if parens {
            out.push(u16::from(b')'));
        }
        out
    }

    /// `makeChange` of the missing `await` fix.
    fn add_await(&mut self, fixes: &mut Fixes, tracker: &mut Tracker, code: u32, site: Node) {
        let parent = self.parent(site);
        let callable = [d::This_expression_is_not_callable.code, d::This_expression_is_not_constructable.code].contains(&code);
        if self.kind(parent) == k::FOR_OF_STATEMENT && self.expression(parent) == site && self.is_async_iterable(site) {
            // Making it `for await` takes the printer's work; left out.
            return;
        }
        if self.kind(site) == k::BINARY_EXPRESSION {
            for side in [self.child(site, F::Left), self.child(site, F::Right)] {
                let t = self.get_type_of_node(side);
                if self.get_promised_type_of_promise(t, Node::NONE).is_some() {
                    let text = self.awaited_text(side);
                    self.replace(tracker, side, text);
                }
            }
        } else if code == d::Property_0_does_not_exist_on_type_1.code && self.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION {
            let target = self.expression(parent);
            self.parenthesized_await(fixes, tracker, target);
        } else if callable && matches!(self.kind(parent), k::CALL_EXPRESSION | k::NEW_EXPRESSION) {
            self.parenthesized_await(fixes, tracker, site);
        } else {
            let text = self.awaited_text(site);
            self.replace(tracker, site, text);
        }
    }

    fn parenthesized_await(&mut self, fixes: &mut Fixes, tracker: &mut Tracker, expression: Node) {
        let mut text = units("(");
        text.extend(self.awaited_text(expression));
        text.push(u16::from(b')'));
        // `insertLeadingSemicolonIfNeeded`
        if self.needs_leading_semicolon(fixes, expression) {
            let at = self.fix_start(expression);
            tracker.changes.push((expression.file, at, at, units(";")));
        }
        self.replace(tracker, expression, text);
    }

    fn needs_leading_semicolon(&mut self, fixes: &mut Fixes, node: Node) -> bool {
        let written = fixes.written;
        let mut cst = Cst::new(&mut fixes.tree, fixes.text);
        let Some(preceding) = cst.preceding_token(self.pos(node) as usize, None, false) else { return false };
        let end = cst.end(preceding);
        let mut context = if (preceding as usize) < written { preceding } else { cst.parent(preceding) };
        if context == preceding {
            context = cst.parent(preceding);
        }
        while context != 0 && cst.end(context) == end {
            let kind = cst.kind(context);
            let comma = matches!(kind, k::CALL_SIGNATURE | k::CONSTRUCT_SIGNATURE | k::INDEX_SIGNATURE | k::PROPERTY_SIGNATURE | k::METHOD_SIGNATURE);
            let function = matches!(kind, k::FUNCTION_DECLARATION | k::CONSTRUCTOR | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR);
            let module = kind == k::MODULE_DECLARATION;
            let statement = matches!(kind, k::VARIABLE_STATEMENT | k::EXPRESSION_STATEMENT | k::DO_STATEMENT | k::CONTINUE_STATEMENT
                | k::BREAK_STATEMENT | k::RETURN_STATEMENT | k::THROW_STATEMENT | k::DEBUGGER_STATEMENT | k::PROPERTY_DECLARATION
                | k::TYPE_ALIAS_DECLARATION | k::IMPORT_DECLARATION | k::IMPORT_EQUALS_DECLARATION | k::EXPORT_DECLARATION
                | k::NAMESPACE_EXPORT_DECLARATION | k::EXPORT_ASSIGNMENT);
            if comma || function || module || statement {
                let last = cst.last_token(context);
                let last_kind = last.map(|t| cst.kind(t));
                if last_kind == Some(k::SEMICOLON_TOKEN) || comma && last_kind == Some(k::COMMA_TOKEN) {
                    return false;
                }
                let block = cst.children(context).last().is_some_and(|&c| matches!(cst.kind(c), k::BLOCK | k::MODULE_BLOCK));
                if (module || function) && block {
                    return false;
                }
                if kind == k::DO_STATEMENT {
                    return true;
                }
                let next = cst.skip_trivia(end);
                return next < fixes.text.len() && fixes.text[next] != u16::from(b'}') && Self::line_of(fixes.text, end) != Self::line_of(fixes.text, next);
            }
            context = cst.parent(context);
        }
        false
    }

    /// The names in the error's expression whose initializers could take the `await` instead.
    fn awaitable_identifiers(&mut self, expression: Node) -> Option<(Vec<Node>, bool)> {
        let parent = self.parent(expression);
        if self.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION && self.kind(self.expression(parent)) == k::IDENTIFIER {
            return Some((vec![self.expression(parent)], true));
        }
        if self.kind(expression) == k::IDENTIFIER {
            return Some((vec![expression], true));
        }
        if self.kind(expression) == k::BINARY_EXPRESSION {
            let mut sides = Vec::new();
            let mut complete = true;
            for side in [self.child(expression, F::Left), self.child(expression, F::Right)] {
                let t = self.get_type_of_node(side);
                if self.get_promised_type_of_promise(t, Node::NONE).is_some() {
                    if self.kind(side) != k::IDENTIFIER {
                        complete = false;
                        continue;
                    }
                    sides.push(side);
                }
            }
            return (!sides.is_empty()).then_some((sides, complete));
        }
        None
    }

    fn awaitable_initializers(&mut self, fixes: &mut Fixes, expression: Node) -> Vec<(Node, SymbolId)> {
        let mut found = Vec::new();
        let Some((identifiers, _)) = self.awaitable_identifiers(expression) else { return found };
        for identifier in identifiers {
            let symbol = self.get_symbol_at_location(identifier);
            if symbol == 0 {
                continue;
            }
            let declaration = self.symbol(symbol).value_declaration;
            if declaration.is_none() || self.kind(declaration) != k::VARIABLE_DECLARATION {
                continue;
            }
            let name = self.name(declaration);
            let statement = self.find_ancestor(declaration, |c, n| c.kind(n) == k::VARIABLE_STATEMENT);
            let initializer = self.initializer(declaration);
            if statement.is_none()
                || self.type_node(declaration).is_some()
                || initializer.is_none()
                || declaration.file != fixes.file
                || self.has_modifier(statement, crate::generated::flags::modifier_flags::EXPORT)
                || self.kind(name) != k::IDENTIFIER
                || !self.is_inside_awaitable_body(initializer)
            {
                continue;
            }
            let diagnostics = self.semantic_diagnostics(fixes.file as usize);
            let mut elsewhere = false;
            for reference in self.references_of(symbol, name) {
                if reference == identifier {
                    continue;
                }
                let above = self.parent(reference);
                let at = match self.kind(above) {
                    k::PROPERTY_ACCESS_EXPRESSION => self.name(above),
                    k::BINARY_EXPRESSION => above,
                    _ => reference,
                };
                let (start, end) = (self.fix_start(at), self.end(at));
                let also = diagnostics.iter().find(|x| x.start == start && x.start + x.length == end)
                    .is_some_and(|x| AWAIT_CODES.iter().any(|m| m.code == x.message.code))
                    || {
                        let t = self.get_type_of_node(at);
                        self.flags(t) & crate::generated::flags::type_flags::ANY != 0
                    };
                if !also {
                    elsewhere = true;
                    break;
                }
            }
            if !elsewhere {
                found.push((initializer, symbol));
            }
        }
        found
    }

    fn fix_add_missing_await(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32, length: u32, out: &mut Vec<CodeFix>) {
        let expression = self.await_error_expression(fixes, code, start, length);
        if expression.is_none() {
            return;
        }
        let initializers = self.awaitable_initializers(fixes, expression);
        if !initializers.is_empty() {
            let mut tracker = Tracker::default();
            for &(initializer, _) in &initializers {
                self.add_await(fixes, &mut tracker, code, initializer);
            }
            let message = match initializers.as_slice() {
                [(_, symbol)] => description(d::Add_await_to_initializer_for_0, &[&self.symbol_name(*symbol)]),
                _ => description(d::Add_await_to_initializers, &[]),
            };
            self.fix(fixes, tracker, "addMissingAwaitToInitializer", message, out);
        }
        let mut tracker = Tracker::default();
        self.add_await(fixes, &mut tracker, code, expression);
        self.fix(fixes, tracker, "addMissingAwait", description(d::Add_await, &[]), out);
    }

    fn fix_await_in_sync_function(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let mut function = self.token_parent(token);
        while function.is_some() && !self.is_function_like(function) {
            function = self.parent(function);
        }
        if function.is_none() {
            return;
        }
        let written = self.node_text(function);
        let from = self.fix_start(function);
        let insert_before = match self.kind(function) {
            k::METHOD_DECLARATION => self.fix_start(self.name(function)),
            k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION => {
                let mut cst = Cst::new(&mut fixes.tree, fixes.text);
                let Some(keyword) = cst.child_of_kind(function.id, k::FUNCTION_KEYWORD) else { return };
                cst.start(keyword) as u32
            }
            k::ARROW_FUNCTION => {
                let kind = if self.has_list(function, F::TypeParameters) { k::LESS_THAN_TOKEN } else { k::OPEN_PAREN_TOKEN };
                let mut cst = Cst::new(&mut fixes.tree, fixes.text);
                match cst.child_of_kind(function.id, kind) {
                    Some(token) => cst.start(token) as u32,
                    None => match self.parameters_of(function).first() {
                        Some(&first) => self.fix_start(first),
                        None => return,
                    },
                }
            }
            _ => return,
        };
        let _ = (written, from);
        let mut return_type = self.type_node(function);
        if return_type.is_none() {
            let above = self.parent(function);
            if above.is_some() && self.kind(above) == k::VARIABLE_DECLARATION {
                let declared = self.type_node(above);
                if declared.is_some() && self.kind(declared) == k::FUNCTION_TYPE {
                    return_type = self.type_node(declared);
                }
            }
        }
        let mut tracker = Tracker::default();
        if return_type.is_some() {
            let text = self.node_text(return_type);
            let promise = self.kind(return_type) == k::TYPE_REFERENCE && {
                let name = self.child(return_type, F::TypeName);
                self.kind(name) == k::IDENTIFIER && self.text_u16(name) == units("Promise").as_slice()
            };
            if !promise {
                let mut wrapped = units("Promise<");
                wrapped.extend(text);
                wrapped.push(u16::from(b'>'));
                self.replace(&mut tracker, return_type, wrapped);
            }
        }
        tracker.changes.push((function.file, insert_before, insert_before, units("async ")));
        self.fix(fixes, tracker, "fixAwaitInSyncFunction", description(d::Add_async_modifier_to_containing_function, &[]), out);
    }

    fn fix_disable_js(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let file = fixes.file;
        if !self.is_in_js_file(self.source_file_node(file)) || !self.is_check_js_enabled_for_file(file) {
            return;
        }
        let directive = self.program.files[file as usize].tree.check_js_directive.as_ref().map(|c| (c.pos, c.end));
        let file_name = self.program.files[file as usize].file_name.clone();
        if self.is_valid_comment_location(fixes, start) {
            let text = fixes.text;
            let line_start = Self::line_start(text, Self::line_of(text, start as usize));
            let mut first = line_start;
            while first < text.len() && chars::is_white_space_single_line(i32::from(text[first])) {
                first += 1;
            }
            let at_line_start = self.is_valid_comment_location(fixes, first as u32);
            let target = if at_line_start { first as u32 } else { start };
            let token = self.token_for(fixes, target);
            let mut comment = Vec::new();
            if !at_line_start {
                comment.push(10);
            }
            comment.extend(units("// @ts-ignore\n"));
            comment.extend_from_slice(&text[line_start..first]);
            let mut tracker = Tracker::default();
            tracker.changes.push((file, token.start, token.start, comment));
            self.fix(fixes, tracker, "disableJsDiagnostics", description(d::Ignore_this_error_message, &[]), out);
        }
        let (start, length) = directive.map_or((0, 0), |(pos, end)| (pos, end - pos));
        let new_text = units(if directive.is_some() { "// @ts-nocheck" } else { "// @ts-nocheck\n" });
        out.push(CodeFix {
            fix_name: "disableJsDiagnostics",
                install: None,
            description: description(d::Disable_checking_for_this_file, &[]),
            changes: vec![FileTextChanges { file_name, changes: vec![TextChange { start, length, new_text }] }],
        });
    }

    /// `isValidLocationToAddComment`
    fn is_valid_comment_location(&mut self, fixes: &mut Fixes, position: u32) -> bool {
        let position = position as usize;
        let mut cst = Cst::new(&mut fixes.tree, fixes.text);
        if ferroedit_ts_services::formatting::is_in_comment(&mut cst, position) {
            return false;
        }
        let token = cst.token_at(position);
        let kind = cst.kind(token);
        let inside = cst.start(token) < position && position < cst.end(token);
        !(kind == k::JSX_TEXT
            || inside && matches!(kind, k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::TEMPLATE_HEAD | k::TEMPLATE_MIDDLE | k::TEMPLATE_TAIL))
    }

    // ---- textChanges -------------------------------------------------------------------------

    pub(crate) fn token_for(&self, fixes: &mut Fixes, position: u32) -> Token {
        let written = fixes.written;
        let mut cst = Cst::new(&mut fixes.tree, fixes.text);
        let mut id = cst.token_at(position as usize);
        let (kind, start, end) = (cst.kind(id), cst.start(id) as u32, cst.end(id) as u32);
        let real = (id as usize) < written;
        while id as usize >= written {
            id = cst.parent(id);
        }
        Token { node: Node { file: fixes.file, id }, written: real, kind, start, end }
    }

    /// The node a token is a child of.
    pub(crate) fn token_parent(&self, token: Token) -> Node {
        if token.written {
            self.parent(token.node)
        } else {
            token.node
        }
    }

    pub(crate) fn fix_start(&self, n: Node) -> u32 {
        u::token_pos_of_node(self.tree(n), self.source(n), n.id) as u32
    }

    fn line_start_position(text: &[u16], position: usize) -> usize {
        let mut at = position;
        while at > 0 && !is_line_break(i32::from(text[at - 1])) {
            at -= 1;
        }
        at
    }

    fn line_of(text: &[u16], position: usize) -> usize {
        let mut line = 0;
        let mut i = 0;
        while i < position && i < text.len() {
            let c = text[i];
            if is_line_break(i32::from(c)) && !(c == 13 && text.get(i + 1) == Some(&10)) {
                line += 1;
            }
            i += 1;
        }
        line
    }

    fn line_start(text: &[u16], line: usize) -> usize {
        let mut current = 0;
        let mut i = 0;
        while current < line && i < text.len() {
            let c = text[i];
            i += 1;
            if is_line_break(i32::from(c)) && !(c == 13 && text.get(i) == Some(&10)) {
                current += 1;
            }
        }
        i
    }

    /// `getAdjustedStartPosition` with `leadingTriviaOption`: 0 excludes, 1 takes all, 2 starts at
    /// the line of the JSDoc, 3 at the start of the line.
    pub(crate) fn adjusted_start(&self, n: Node, leading: u8) -> u32 {
        let text = self.source(n);
        let start = self.fix_start(n) as usize;
        if leading == 0 {
            return start as u32;
        }
        if leading == 3 {
            let line = Self::line_start_position(text, start);
            return if line >= self.pos(n) as usize && line < self.end(n) as usize { line as u32 } else { start as u32 };
        }
        let full = self.pos(n) as usize;
        if leading == 4 {
            let full = self.pos(n) as usize;
            if full == start {
                return start as u32;
            }
            let full_line = Self::line_start_position(text, full);
            if Self::line_start_position(text, start) == full_line {
                return start as u32;
            }
        }
        if leading == 2 {
            if let Some(first) = self.js_doc_ranges(n).first() {
                return Self::line_start_position(text, *first) as u32;
            }
        }
        if full == start {
            return start as u32;
        }
        let full_line = Self::line_start_position(text, full);
        let start_line = Self::line_start_position(text, start);
        if start_line == full_line {
            return if leading == 1 { full as u32 } else { start as u32 };
        }
        let next = Self::line_start(text, Self::line_of(text, full_line) + usize::from(full > 0));
        let mut adjusted = next;
        while adjusted < text.len() && (chars::is_white_space_single_line(i32::from(text[adjusted])) || is_line_break(i32::from(text[adjusted]))) {
            adjusted += 1;
        }
        Self::line_start_position(text, adjusted) as u32
    }

    /// Where the JSDoc comments before a node start.
    fn js_doc_ranges(&self, n: Node) -> Vec<usize> {
        let text = self.source(n);
        let pos = self.pos(n) as usize;
        let mut ranges = chars::trailing_comment_ranges(text, pos);
        ranges.extend(chars::leading_comment_ranges(text, pos));
        ranges
            .iter()
            .filter(|r| {
                let at = r.pos as usize;
                text.get(at + 1) == Some(&u16::from(b'*')) && text.get(at + 2) == Some(&u16::from(b'*')) && text.get(at + 3) != Some(&u16::from(b'/'))
            })
            .map(|r| r.pos as usize)
            .collect()
    }

    /// `getAdjustedEndPosition`: `exclude` keeps the node's end, else the rest of its line goes.
    pub(crate) fn adjusted_end(&self, n: Node, exclude: bool) -> u32 {
        let text = self.source(n);
        let end = self.end(n) as usize;
        if exclude {
            return end as u32;
        }
        let new_end = skip_trivia_ex(text, end, true, false, false);
        if new_end != end && new_end > 0 && is_line_break(i32::from(text[new_end - 1])) {
            new_end as u32
        } else {
            end as u32
        }
    }

    fn start_in_list(&self, n: Node) -> u32 {
        let text = self.source(n);
        skip_trivia_ex(text, self.adjusted_start(n, 1) as usize, false, true, false) as u32
    }

    /// The elements of the list that holds a node, without the commas.
    fn containing_list_of(&self, fixes: &mut Fixes, n: Node) -> Vec<Node> {
        // A comment's tags have no tokens of their own to list.
        let parent = self.parent(n);
        if self.kind(parent) == k::JS_DOC_TEMPLATE_TAG {
            return self.elements(parent, F::TypeParameters);
        }
        let mut cst = Cst::new(&mut fixes.tree, fixes.text);
        let Some(list) = cst.containing_list(n.id) else { return vec![n] };
        let children = cst.children(list);
        let written = fixes.written;
        children
            .iter()
            // Tokens, such as the commas, are not elements.
            .filter(|&&c| (c as usize) < written && cst.kind(c) != k::COMMA_TOKEN)
            .map(|&c| Node { file: n.file, id: c })
            .collect()
    }

    fn delete_range(&self, tracker: &mut Tracker, file: u32, pos: u32, end: u32) {
        tracker.changes.push((file, pos, end, Vec::new()));
    }

    fn delete_node(&self, tracker: &mut Tracker, n: Node, leading: u8, exclude_trailing: bool) {
        let (pos, end) = (self.adjusted_start(n, leading), self.adjusted_end(n, exclude_trailing));
        self.delete_range(tracker, n.file, pos, end);
    }

    /// Replaces a node with a node the printer writes as `text`.
    pub(crate) fn replace(&self, tracker: &mut Tracker, n: Node, text: Vec<u16>) {
        tracker.printed.push(tracker.changes.len());
        tracker.changes.push((n.file, self.fix_start(n), self.end(n), text));
    }

    /// Replaces a node with `text` as it is.
    fn replace_text(&self, tracker: &mut Tracker, n: Node, text: Vec<u16>) {
        tracker.changes.push((n.file, self.fix_start(n), self.end(n), text));
    }

    /// The text of a change as the formatter leaves it where it goes.
    pub(crate) fn formatted(&self, file: u32, pos: u32, end: u32, text: &[u16], options: &Settings) -> Vec<u16> {
        let source = &self.program.files[file as usize];
        let mut new = source.text[..pos as usize].to_vec();
        new.extend_from_slice(text);
        new.extend_from_slice(&source.text[end as usize..]);
        let script_kind = crate::program::script_kind_of(&source.file_name, &self.program.options);
        let mut tree = parse_source_file(
            &source.file_name,
            &new,
            ParseOptions { language_version: self.program.options.emit_script_target(), script_kind, module_detection: ModuleDetection::Auto { react_jsx: false } },
        );
        let (from, to) = (pos as usize, pos as usize + text.len());
        let mut out = text.to_vec();
        // `applyChanges`: last reported first, each on the text as the ones before left it. The
        // formatter does not report in the order of positions (a removed semicolon comes after
        // the space that follows it), and TypeScript's result shows that.
        let edits = format_selection(&mut tree, &new, from, to, options);
        for edit in edits.iter().rev() {
            // What is added at either end lies outside the node.
            let outside = edit.length == 0 && (edit.start == from || edit.start == to);
            // The line after a decorator is not indented again.
            if text.first() == Some(&u16::from(b'@')) && edit.start > from && new.get(edit.start - 1) == Some(&10) {
                continue;
            }
            if !outside && edit.start >= from && edit.start + edit.length <= to && edit.start - from + edit.length <= out.len() {
                out.splice(edit.start - from..edit.start - from + edit.length, edit.new_text.iter().copied());
            }
        }
        out
    }

    fn delete_node_in_list(&self, fixes: &mut Fixes, tracker: &mut Tracker, in_lists: &mut Vec<Node>, n: Node) {
        let list = self.containing_list_of(fixes, n);
        let Some(index) = list.iter().position(|&c| c == n) else { return };
        if list.len() == 1 {
            self.delete_node(tracker, n, 1, false);
            return;
        }
        in_lists.push(n);
        let pos = self.start_in_list(n);
        let end = if index == list.len() - 1 {
            self.adjusted_end(n, false)
        } else {
            self.end_in_list(fixes, n, index.checked_sub(1).map(|i| list[i]), list[index + 1])
        };
        self.delete_range(tracker, n.file, pos, end);
    }

    fn end_in_list(&self, fixes: &mut Fixes, n: Node, previous: Option<Node>, next: Node) -> u32 {
        let text = self.source(n);
        let end = self.start_in_list(next);
        let Some(previous) = previous else { return end };
        if Self::line_of(text, self.adjusted_end(n, false) as usize) == Self::line_of(text, end as usize) {
            return end;
        }
        let comma = |fixes: &mut Fixes, before: u32| {
            let mut cst = Cst::new(&mut fixes.tree, fixes.text);
            let token = cst.preceding_token(before as usize, None, false)?;
            (cst.kind(token) == k::COMMA_TOKEN).then(|| (cst.start(token), cst.end(token)))
        };
        if let Some((token_start, token_end)) = comma(fixes, self.fix_start(next)) {
            if let Some((previous_start, _)) = comma(fixes, self.fix_start(n)) {
                let _ = previous;
                let at = skip_trivia_ex(text, token_end, true, true, false);
                if Self::line_of(text, previous_start) == Self::line_of(text, token_start) {
                    return if at > 0 && is_line_break(i32::from(text[at - 1])) { at as u32 - 1 } else { at as u32 };
                }
                if text.get(at).is_some_and(|&c| is_line_break(i32::from(c))) {
                    return at as u32;
                }
            }
        }
        end
    }

    /// `finishDeleteDeclarations` and `getTextChangesFromChanges`.
    fn finish(&mut self, fixes: &mut Fixes, mut tracker: Tracker) -> Vec<FileTextChanges> {
        let deleted = std::mem::take(&mut tracker.deleted);
        let mut in_lists: Vec<Node> = Vec::new();
        for &item in &deleted {
            let (node, parameters) = match item {
                Deleted::Node(n) => (n, false),
                Deleted::TypeParameters(n) => (n, true),
            };
            let inside = deleted.iter().any(|other| match *other {
                Deleted::Node(o) => o.file == node.file && o != node && self.pos(o) <= self.pos(node) && self.end(o) >= self.end(node),
                Deleted::TypeParameters(_) => false,
            });
            if inside {
                continue;
            }
            if parameters {
                let list = self.elements(node, F::TypeParameters);
                let (Some(&first), Some(&last)) = (list.first(), list.last()) else { continue };
                let text = self.source(node);
                let pos = self.pos(first) - 1;
                // The list's end is past a trailing comma.
                let mut after = chars::skip_trivia(text, self.end(last) as usize);
                if text.get(after) == Some(&u16::from(b',')) {
                    after = chars::skip_trivia(text, after + 1);
                }
                let end = (after + 1).min(text.len()) as u32;
                self.delete_range(&mut tracker, node.file, pos, end);
            } else {
                self.delete_declaration(fixes, &mut tracker, &mut in_lists, node);
            }
        }
        for &node in &in_lists {
            let list = self.containing_list_of(fixes, node);
            if list.last() != Some(&node) {
                continue;
            }
            let kept = (0..list.len().saturating_sub(1)).rev().find(|&i| !in_lists.contains(&list[i]));
            if let Some(i) = kept {
                let end = self.start_in_list(list[i + 1]);
                self.delete_range(&mut tracker, node.file, self.end(list[i]), end);
            }
        }
        for &i in &tracker.printed {
            let (file, pos, end, text) = tracker.changes[i].clone();
            tracker.changes[i].3 = self.formatted(file, pos, end, &text, &fixes.options);
        }
        let mut files: Vec<u32> = Vec::new();
        for change in &tracker.changes {
            if !files.contains(&change.0) {
                files.push(change.0);
            }
        }
        let mut out = Vec::new();
        for file in files {
            let mut changes: Vec<&(u32, u32, u32, Vec<u16>)> = tracker.changes.iter().filter(|c| c.0 == file).collect();
            changes.sort_by_key(|c| (c.1, c.2));
            let text = &self.program.files[file as usize].text;
            let changes: Vec<TextChange> = changes
                .into_iter()
                .filter(|c| !((c.2 - c.1) as usize == c.3.len() && text[c.1 as usize..].starts_with(&c.3)))
                .map(|c| TextChange { start: c.1, length: c.2 - c.1, new_text: c.3.clone() })
                .collect();
            if !changes.is_empty() {
                out.push(FileTextChanges { file_name: self.program.files[file as usize].file_name.clone(), changes });
            }
        }
        out
    }

    /// `deleteDeclaration`
    pub(crate) fn delete_declaration(&mut self, fixes: &mut Fixes, tracker: &mut Tracker, in_lists: &mut Vec<Node>, node: Node) {
        let parent = self.parent(node);
        match self.kind(node) {
            k::PARAMETER => {
                if self.kind(parent) == k::ARROW_FUNCTION
                    && self.parameters_of(parent).len() == 1
                    // An arrow that starts at its parameter has none of its own.
                    && (self.fix_start(node) == self.fix_start(parent) || !self.has_parentheses(fixes, node))
                {
                    self.replace_text(tracker, node, units("()"));
                } else {
                    self.delete_node_in_list(fixes, tracker, in_lists, node);
                }
            }
            k::IMPORT_DECLARATION | k::IMPORT_EQUALS_DECLARATION => {
                let first_import = self
                    .elements(self.source_file_node(node.file), F::Statements)
                    .into_iter()
                    .find(|&s| matches!(self.kind(s), k::IMPORT_DECLARATION | k::IMPORT_EQUALS_DECLARATION));
                let leading = if first_import == Some(node) { 0 } else if !self.js_doc_ranges(node).is_empty() { 2 } else { 3 };
                self.delete_node(tracker, node, leading, false);
            }
            k::BINDING_ELEMENT => {
                let keep_comma = self.kind(parent) == k::ARRAY_BINDING_PATTERN
                    && self.elements(parent, F::Elements).last() != Some(&node);
                if keep_comma {
                    self.delete_node(tracker, node, 1, false);
                } else {
                    self.delete_node_in_list(fixes, tracker, in_lists, node);
                }
            }
            k::VARIABLE_DECLARATION => self.delete_variable_declaration(fixes, tracker, in_lists, node),
            k::TYPE_PARAMETER => self.delete_node_in_list(fixes, tracker, in_lists, node),
            k::IMPORT_SPECIFIER => {
                if self.elements(parent, F::Elements).len() == 1 {
                    self.delete_import_binding(fixes, tracker, parent);
                } else {
                    self.delete_node_in_list(fixes, tracker, in_lists, node);
                }
            }
            k::NAMESPACE_IMPORT => self.delete_import_binding(fixes, tracker, node),
            k::SEMICOLON_TOKEN => self.delete_node(tracker, node, 1, true),
            k::FUNCTION_DECLARATION | k::CLASS_DECLARATION => {
                let leading = if !self.js_doc_ranges(node).is_empty() { 2 } else { 3 };
                self.delete_node(tracker, node, leading, false);
            }
            _ => {
                if self.kind(parent) == k::IMPORT_CLAUSE && self.name(parent) == node {
                    self.delete_default_import(fixes, tracker, parent);
                } else if self.kind(parent) == k::CALL_EXPRESSION && self.elements(parent, F::Arguments).contains(&node) {
                    self.delete_node_in_list(fixes, tracker, in_lists, node);
                } else {
                    self.delete_node(tracker, node, 1, false);
                }
            }
        }
    }

    fn delete_default_import(&mut self, fixes: &mut Fixes, tracker: &mut Tracker, clause: Node) {
        if self.child(clause, F::NamedBindings).is_none() {
            self.delete_node(tracker, self.parent(clause), 1, false);
            return;
        }
        let name = self.name(clause);
        let next = self.token_for(fixes, self.end(name));
        if next.kind == k::COMMA_TOKEN {
            let end = skip_trivia_ex(self.source(clause), next.end as usize, false, true, false) as u32;
            self.delete_range(tracker, clause.file, self.fix_start(name), end);
        } else {
            self.delete_node(tracker, name, 1, false);
        }
    }

    fn delete_import_binding(&mut self, fixes: &mut Fixes, tracker: &mut Tracker, bindings: Node) {
        let clause = self.parent(bindings);
        if self.name(clause).is_some() {
            let previous = self.token_for(fixes, self.pos(bindings) - 1);
            self.delete_range(tracker, bindings.file, previous.start, self.end(bindings));
        } else {
            let declaration = self.find_ancestor(bindings, |c, n| c.kind(n) == k::IMPORT_DECLARATION);
            self.delete_node(tracker, declaration, 1, false);
        }
    }

    fn delete_variable_declaration(&mut self, fixes: &mut Fixes, tracker: &mut Tracker, in_lists: &mut Vec<Node>, node: Node) {
        let parent = self.parent(node);
        if self.kind(parent) == k::CATCH_CLAUSE {
            let text = self.source(node);
            let open = chars::skip_trivia(text, self.pos(parent) as usize + "catch".len());
            let open = if text.get(open) == Some(&u16::from(b'(')) { open } else { chars::skip_trivia(text, self.fix_start(parent) as usize + 5) };
            let close = chars::skip_trivia(text, self.end(node) as usize);
            let end = {
                let after = skip_trivia_ex(text, close + 1, true, false, false);
                if after != close + 1 && after > 0 && is_line_break(i32::from(text[after - 1])) { after } else { close + 1 }
            };
            self.delete_range(tracker, node.file, open as u32, end as u32);
            return;
        }
        if self.elements(parent, F::Declarations).len() != 1 {
            self.delete_node_in_list(fixes, tracker, in_lists, node);
            return;
        }
        let outer = self.parent(parent);
        match self.kind(outer) {
            k::FOR_OF_STATEMENT | k::FOR_IN_STATEMENT => self.replace_text(tracker, node, units("{}")),
            k::FOR_STATEMENT => self.delete_node(tracker, parent, 1, false),
            k::VARIABLE_STATEMENT => {
                let leading = if !self.js_doc_ranges(outer).is_empty() { 2 } else { 3 };
                self.delete_node(tracker, outer, leading, false);
            }
            _ => {}
        }
    }

    pub(crate) fn fix(&mut self, fixes: &mut Fixes, tracker: Tracker, fix_name: &'static str, description: Vec<u16>, out: &mut Vec<CodeFix>) {
        let changes = self.finish(fixes, tracker);
        out.push(CodeFix { fix_name, description, changes, install: None });
    }

    /// `fix`, only when it changes something.
    pub(crate) fn fix_if_changed(&mut self, fixes: &mut Fixes, tracker: Tracker, fix_name: &'static str, description: Vec<u16>, out: &mut Vec<CodeFix>) {
        let changes = self.finish(fixes, tracker);
        if !changes.is_empty() {
            out.push(CodeFix { fix_name, description, changes, install: None });
        }
    }

    pub(crate) fn node_text(&self, n: Node) -> Vec<u16> {
        self.source(n)[self.fix_start(n) as usize..self.end(n) as usize].to_vec()
    }

    // ---- the fixes ---------------------------------------------------------------------------

    fn fix_add_missing_const(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let node = token.node;
        let parent = self.token_parent(token);
        let destructuring = |c: &Self, n: Node| {
            matches!(c.kind(n), k::IDENTIFIER | k::ARRAY_LITERAL_EXPRESSION | k::OBJECT_LITERAL_EXPRESSION | k::PROPERTY_ASSIGNMENT | k::SHORTHAND_PROPERTY_ASSIGNMENT)
        };
        let mut current = node;
        let mut target = Node::NONE;
        while current.is_some() {
            let above = self.parent(current);
            if above.is_some() && matches!(self.kind(above), k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT) {
                if self.initializer(above) == current {
                    target = current;
                }
                break;
            }
            if !destructuring(self, current) {
                break;
            }
            current = above;
        }
        if target.is_none() && self.kind(parent) == k::BINARY_EXPRESSION && self.operator(parent) == k::EQUALS_TOKEN {
            if self.kind(self.parent(parent)) == k::EXPRESSION_STATEMENT {
                target = node;
            }
        }
        if target.is_none() && self.kind(parent) == k::ARRAY_LITERAL_EXPRESSION {
            let every = self.elements(parent, F::Elements).into_iter().all(|e| {
                let identifier = if self.kind(e) == k::IDENTIFIER {
                    e
                } else if self.kind(e) == k::BINARY_EXPRESSION && self.operator(e) == k::EQUALS_TOKEN {
                    self.child(e, F::Left)
                } else {
                    Node::NONE
                };
                identifier.is_some() && self.kind(identifier) == k::IDENTIFIER && self.get_symbol_at_location(identifier) == 0
            });
            if !every {
                return;
            }
            target = parent;
        }
        if target.is_none() {
            let mut current = node;
            while current.is_some() {
                let above = self.parent(current);
                if above.is_some() && self.kind(above) == k::EXPRESSION_STATEMENT {
                    if !self.could_be_declaration(current) {
                        return;
                    }
                    target = current;
                    break;
                }
                if !matches!(self.kind(current), k::IDENTIFIER | k::BINARY_EXPRESSION | k::COMMA_TOKEN) {
                    break;
                }
                current = above;
            }
        }
        if target.is_none() {
            return;
        }
        let mut tracker = Tracker::default();
        let at = self.fix_start(target);
        tracker.changes.push((target.file, at, at, units("const ")));
        self.fix_if_changed(fixes, tracker, "addMissingConst", description(d::Add_const_to_unresolved_variable, &[]), out);
    }

    fn could_be_declaration(&mut self, expression: Node) -> bool {
        if self.kind(expression) != k::BINARY_EXPRESSION {
            return false;
        }
        let (left, right) = (self.child(expression, F::Left), self.child(expression, F::Right));
        if self.operator(expression) == k::COMMA_TOKEN {
            return self.could_be_declaration(left) && self.could_be_declaration(right);
        }
        self.operator(expression) == k::EQUALS_TOKEN && self.kind(left) == k::IDENTIFIER && self.get_symbol_at_location(left) == 0
    }

    fn fix_nan_equality(&mut self, fixes: &mut Fixes<'p>, start: u32, length: u32, out: &mut Vec<CodeFix>) {
        let file = fixes.file as usize;
        let found = self.semantic_diagnostics(file).into_iter().find(|x| x.start == start && x.length == length);
        let Some(diagnostic) = found else { return };
        let Some(related) = diagnostic.related.iter().find(|r| r.message.code == d::Did_you_mean_0.code) else { return };
        if related.file != Some(file) {
            return;
        }
        let token = self.token_for(fixes, related.start);
        let mut node = token.node;
        while node.is_some() && !(self.fix_start(node) == related.start && self.end(node) == related.start + related.length) {
            node = self.parent(node);
        }
        if node.is_none() {
            return;
        }
        let expression = self.parent(node);
        if self.kind(expression) != k::BINARY_EXPRESSION {
            return;
        }
        let message = flatten(&related.message);
        let quote = u16::from(b'\'');
        let (Some(open), Some(close)) = (message.iter().position(|&c| c == quote), message.iter().rposition(|&c| c == quote)) else { return };
        let suggestion = message[open + 1..close].to_vec();
        let operator = self.operator(expression);
        let mut replaced = Vec::new();
        if matches!(operator, k::EXCLAMATION_EQUALS_EQUALS_TOKEN | k::EXCLAMATION_EQUALS_TOKEN) {
            replaced.push(u16::from(b'!'));
        }
        replaced.extend(units("Number.isNaN("));
        replaced.extend(self.node_text(node));
        replaced.push(u16::from(b')'));
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, expression, replaced);
        self.fix(fixes, tracker, "fixNaNEquality", description(d::Use_0, &[&suggestion]), out);
    }

    fn fix_extends_interface(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let mut class = token.node;
        while class.is_some() && !self.is_class_like(class) {
            class = self.parent(class);
        }
        if class.is_none() {
            return;
        }
        let clauses = self.elements(class, F::HeritageClauses);
        let Some(&first) = clauses.first() else { return };
        let keyword = self.fix_start(first);
        let text = self.source(first);
        if !text[keyword as usize..].starts_with(&units("extends")) {
            return;
        }
        let mut tracker = Tracker::default();
        tracker.changes.push((first.file, keyword, keyword + 7, units("implements")));
        if clauses.len() == 2 {
            let second = clauses[1];
            let implements = self.fix_start(second);
            if text[implements as usize..].starts_with(&units("implements")) {
                let full = self.pos(second);
                tracker.changes.push((first.file, full, full, units(",")));
                let mut end = implements as usize + 10;
                while end < text.len() && chars::is_white_space_single_line(i32::from(text[end])) {
                    end += 1;
                }
                tracker.changes.push((first.file, implements, end as u32, Vec::new()));
            }
        }
        let changes_of = description(d::Change_extends_to_implements, &[]);
        self.fix(fixes, tracker, "extendsInterfaceBecomesImplements", changes_of, out);
    }

    fn fix_property_assignment(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let node = self.token_parent(token);
        if self.kind(node) != k::SHORTHAND_PROPERTY_ASSIGNMENT {
            return;
        }
        let (name, value) = (self.name(node), self.child(node, F::ObjectAssignmentInitializer));
        if value.is_none() {
            return;
        }
        let mut replaced = self.node_text(name);
        replaced.extend(units(": "));
        replaced.extend(self.node_text(value));
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, node, replaced);
        self.fix(fixes, tracker, "fixPropertyAssignment", description(d::Change_0_to_1, &[&units("="), &units(":")]), out);
    }

    fn fix_forgotten_this(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        if !token.written || !matches!(token.kind, k::IDENTIFIER | k::PRIVATE_IDENTIFIER) {
            return;
        }
        let node = token.node;
        let class_name = if code == d::Cannot_find_name_0_Did_you_mean_the_static_member_1_0.code {
            let mut class = node;
            while class.is_some() && !self.is_class_like(class) {
                class = self.parent(class);
            }
            if class.is_none() || self.name(class).is_none() {
                return;
            }
            Some(self.node_text(self.name(class)))
        } else {
            None
        };
        let qualifier = class_name.unwrap_or_else(|| units("this"));
        let mut replaced = qualifier.clone();
        replaced.push(u16::from(b'.'));
        replaced.extend(self.node_text(node));
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, node, replaced);
        self.fix(fixes, tracker, "forgottenThisPropertyAccess", description(d::Add_0_to_unresolved_variable, &[&qualifier]), out);
    }

    fn fix_unreachable_code(&mut self, fixes: &mut Fixes<'p>, start: u32, length: u32, out: &mut Vec<CodeFix>) {
        if self.has_parse_diagnostics(fixes.file) {
            return;
        }
        let token = self.token_for(fixes, start);
        let mut statement = token.node;
        while statement.is_some() && !u::is_statement(self.tree(statement), statement.id) {
            statement = self.parent(statement);
        }
        if statement.is_none() || self.fix_start(statement) != token.start {
            return;
        }
        let parent = self.parent(statement);
        let block = self.kind(parent) == k::BLOCK;
        let container = self.parent(if block { parent } else { statement });
        let mut tracker = Tracker::default();
        let mut done = false;
        if !block || self.elements(parent, F::Statements).first() == Some(&statement) {
            match self.kind(container) {
                k::IF_STATEMENT if self.child(container, F::ElseStatement).is_some() => {
                    if !block {
                        self.replace(&mut tracker, statement, units("{ }"));
                        done = true;
                    }
                }
                k::IF_STATEMENT | k::WHILE_STATEMENT | k::FOR_STATEMENT => {
                    tracker.deleted.push(Deleted::Node(container));
                    done = true;
                }
                _ => {}
            }
        }
        if !done {
            if block {
                let end = start + length;
                let statements = self.elements(parent, F::Statements);
                let from = statements.iter().position(|&s| s == statement).unwrap_or(0);
                let mut last = statement;
                for &s in &statements[from..] {
                    if self.pos(s) >= end {
                        break;
                    }
                    last = s;
                }
                let (pos, end) = (self.adjusted_start(statement, 1), self.adjusted_end(last, false));
                self.delete_range(&mut tracker, statement.file, pos, end);
            } else {
                tracker.deleted.push(Deleted::Node(statement));
            }
        }
        self.fix(fixes, tracker, "fixUnreachableCode", description(d::Remove_unreachable_code, &[]), out);
    }

    fn fix_unused_label(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let labeled = self.token_parent(token);
        if self.kind(labeled) != k::LABELED_STATEMENT {
            return;
        }
        let text = self.source(labeled);
        let statement = self.child(labeled, F::Statement);
        let statement_start = self.fix_start(statement);
        let end = if Self::line_of(text, token.start as usize) == Self::line_of(text, statement_start as usize) {
            statement_start
        } else {
            let colon = chars::skip_trivia(text, token.end as usize);
            skip_trivia_ex(text, colon + 1, true, false, false) as u32
        };
        let mut tracker = Tracker::default();
        self.delete_range(&mut tracker, labeled.file, token.start, end);
        self.fix(fixes, tracker, "fixUnusedLabel", description(d::Remove_unused_label, &[]), out);
    }

    fn fix_missing_call_parentheses(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let parent = self.token_parent(token);
        let name = if self.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION {
            let mut current = parent;
            while self.kind(self.parent(current)) == k::PROPERTY_ACCESS_EXPRESSION {
                current = self.parent(current);
            }
            self.name(current)
        } else if token.written && token.kind == k::IDENTIFIER {
            token.node
        } else {
            return;
        };
        let mut replaced = self.atoms.get(self.text(name)).to_vec();
        replaced.extend(units("()"));
        let mut tracker = Tracker::default();
        self.replace_text(&mut tracker, name, replaced);
        self.fix(fixes, tracker, "fixMissingCallParentheses", description(d::Add_missing_call_parentheses, &[]), out);
    }

    fn fix_bigint_literal(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        if !token.written || token.kind != k::NUMERIC_LITERAL {
            return;
        }
        let mut replaced = self.node_text(token.node);
        replaced.push(u16::from(b'n'));
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, token.node, replaced);
        self.fix(fixes, tracker, "useBigintLiteral", description(d::Convert_to_a_bigint_numeric_literal, &[]), out);
    }

    fn fix_accidental_call_parentheses(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let mut call = token.node;
        while call.is_some() && self.kind(call) != k::CALL_EXPRESSION {
            call = self.parent(call);
        }
        if call.is_none() {
            return;
        }
        let mut tracker = Tracker::default();
        let pos = self.end(self.expression(call));
        self.delete_range(&mut tracker, call.file, pos, self.end(call));
        self.fix(fixes, tracker, "removeAccidentalCallParentheses", description(d::Remove_parentheses, &[]), out);
    }

    fn fix_unnecessary_await(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let awaited = self.token_parent(token);
        if token.kind != k::AWAIT_KEYWORD || self.kind(awaited) != k::AWAIT_EXPRESSION {
            return;
        }
        let expression = self.expression(awaited);
        let mut replaced_node = awaited;
        let outer = self.parent(awaited);
        if self.kind(outer) == k::PARENTHESIZED_EXPRESSION {
            let mut left = expression;
            loop {
                left = match self.kind(left) {
                    k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION | k::CALL_EXPRESSION | k::AS_EXPRESSION | k::NON_NULL_EXPRESSION => self.expression(left),
                    k::BINARY_EXPRESSION => self.child(left, F::Left),
                    k::TAGGED_TEMPLATE_EXPRESSION => self.child(left, F::Tag),
                    _ => break,
                };
            }
            if self.kind(left) == k::IDENTIFIER {
                let mut cst = Cst::new(&mut fixes.tree, fixes.text);
                let preceding = cst.preceding_token(self.pos(outer) as usize, None, false);
                if preceding.is_some_and(|t| cst.kind(t) != k::NEW_KEYWORD) {
                    replaced_node = outer;
                }
            }
        }
        let replaced = self.node_text(expression);
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, replaced_node, replaced);
        self.fix(fixes, tracker, "removeUnnecessaryAwait", description(d::Remove_unnecessary_await, &[]), out);
    }

    fn fix_const_to_let(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        if !token.written {
            return;
        }
        let symbol = self.get_symbol_at_location(token.node);
        if symbol == 0 {
            return;
        }
        let value = self.symbol(symbol).value_declaration;
        if value.is_none() {
            return;
        }
        let list = self.parent(value);
        if list.is_none() || self.kind(list) != k::VARIABLE_DECLARATION_LIST {
            return;
        }
        let at = self.fix_start(list);
        if !self.source(list)[at as usize..].starts_with(&units("const")) {
            return;
        }
        let mut tracker = Tracker::default();
        tracker.changes.push((list.file, at, at + 5, units("let")));
        self.fix(fixes, tracker, "fixConvertConstToLet", description(d::Convert_const_to_let, &[]), out);
    }

    fn fix_spelling(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let node = token.node;
        if !token.written {
            return;
        }
        let parent = self.parent(node);
        let parent_kind = self.kind(parent);
        if (code == d::No_overload_matches_this_call.code || code == d::Type_0_is_not_assignable_to_type_1.code) && parent_kind != k::JSX_ATTRIBUTE {
            return;
        }
        let suggested = if parent_kind == k::PROPERTY_ACCESS_EXPRESSION && self.name(parent) == node {
            let expression = self.expression(parent);
            let mut containing = self.get_type_of_expression(expression);
            if self.node_flags(parent) & node_flags::OPTIONAL_CHAIN != 0 {
                containing = self.get_non_nullable_type(containing);
            }
            self.suggested_property(node, containing)
        } else if parent_kind == k::BINARY_EXPRESSION
            && self.operator(parent) == k::IN_KEYWORD
            && self.child(parent, F::Left) == node
            && self.kind(node) == k::PRIVATE_IDENTIFIER
        {
            let right = self.child(parent, F::Right);
            let receiver = self.get_type_of_expression(right);
            self.suggested_property(node, receiver)
        } else if parent_kind == k::QUALIFIED_NAME && self.child(parent, F::Right) == node {
            let left = self.child(parent, F::Left);
            let symbol = self.get_symbol_at_location(left);
            if symbol != 0 && self.symbol(symbol).flags & sf::MODULE != 0 {
                self.suggested_export(node, symbol)
            } else {
                0
            }
        } else if parent_kind == k::IMPORT_SPECIFIER && self.name(parent) == node {
            let declaration = self.find_ancestor(node, |c, n| c.kind(n) == k::IMPORT_DECLARATION);
            let mut found = 0;
            if declaration.is_some() {
                let specifier = self.child(declaration, F::ModuleSpecifier);
                if specifier.is_some() && self.kind(specifier) == k::STRING_LITERAL {
                    let name = String::from_utf16_lossy(self.text_u16(specifier));
                    let source = &self.program.files[node.file as usize];
                    if let Some(&target) = source.resolved_imports.get(&name) {
                        let file_node = self.source_file_node(target as u32);
                        let module = self.node_symbol(file_node);
                        if module != 0 {
                            found = self.suggested_export(node, module);
                        }
                    }
                }
            }
            found
        } else if parent_kind == k::JSX_ATTRIBUTE && self.name(parent) == node {
            let tag = self.find_ancestor(node, |c, n| matches!(c.kind(n), k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT));
            let Some(props) = self.contextual_type_for_argument_at_index(tag, 0) else { return };
            let properties = self.get_properties_of_type(props).to_vec();
            let text = self.text_u16(node).to_vec();
            let specific = match String::from_utf16_lossy(&text).as_str() {
                "for" => Some("htmlFor"),
                "class" => Some("className"),
                _ => None,
            };
            let mut found = 0;
            if let Some(specific) = specific {
                let atom = self.atom(specific);
                found = properties.iter().copied().find(|&p| self.symbol(p).name == atom).unwrap_or(0);
            }
            if found == 0 {
                found = self.get_spelling_suggestion_for_name(&text, &properties, sf::VALUE);
            }
            found
        } else if self.has_modifier(parent, crate::generated::flags::modifier_flags::OVERRIDE)
            && u::is_class_element_kind(parent_kind)
            && self.name(parent) == node
        {
            let mut class = node;
            while class.is_some() && !self.is_class_like(class) {
                class = self.parent(class);
            }
            let base = self.heritage_types(class, k::EXTENDS_KEYWORD).and_then(|b| b.first().copied());
            if let Some(base) = base {
                let base_type = self.get_type_of_node(base);
                let candidates = self.get_properties_of_type(base_type).to_vec();
                let text = self.node_text(node);
                self.get_spelling_suggestion_for_name(&text, &candidates, sf::CLASS_MEMBER)
            } else {
                0
            }
        } else {
            let semantic = self.meaning_from_location(node);
            let mut meaning = 0;
            if semantic & super::quick_info::meaning::NAMESPACE != 0 {
                meaning |= sf::NAMESPACE;
            }
            if semantic & super::quick_info::meaning::TYPE != 0 {
                meaning |= sf::TYPE;
            }
            if semantic & super::quick_info::meaning::VALUE != 0 {
                meaning |= sf::VALUE;
            }
            let name = self.text(node);
            self.resolve_name_for_symbol_suggestion(node, name, meaning)
        };
        if suggested == 0 {
            return;
        }
        let suggestion = self.symbol_name(suggested);
        let target = self.program.options.target.unwrap_or(99);
        let mut tracker = Tracker::default();
        if !chars::is_identifier_text(&suggestion, target) && self.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION {
            let value = self.symbol(suggested).value_declaration;
            let private = value.is_some() && self.name(value).is_some() && self.kind(self.name(value)) == k::PRIVATE_IDENTIFIER;
            if private {
                self.replace(&mut tracker, node, suggestion.clone());
            } else {
                let expression = self.expression(parent);
                let mut replaced = self.node_text(expression);
                replaced.extend(units("["));
                replaced.extend(units(&serde_quote(&suggestion)));
                replaced.extend(units("]"));
                self.replace(&mut tracker, parent, replaced);
            }
        } else {
            self.replace(&mut tracker, node, suggestion.clone());
        }
        self.fix(fixes, tracker, "spelling", description(d::Change_spelling_to_0, &[&suggestion]), out);
    }

    fn suggested_export(&mut self, name: Node, module: SymbolId) -> SymbolId {
        if self.symbol(module).flags & sf::MODULE == 0 {
            return 0;
        }
        let exports = self.get_exports_of_symbol(module);
        let candidates: Vec<SymbolId> = self.table_entries(exports).into_iter().map(|(_, s)| s).collect();
        let text = self.text_u16(name).to_vec();
        self.get_spelling_suggestion_for_name(&text, &candidates, sf::MODULE_MEMBER)
    }

    // ---- smaller fixes -----------------------------------------------------------------------

    fn fix_ancestor(&mut self, fixes: &mut Fixes, start: u32, kinds: &[u16]) -> Node {
        let token = self.token_for(fixes, start);
        let mut node = token.node;
        while node.is_some() && !kinds.contains(&self.kind(node)) {
            node = self.parent(node);
        }
        node
    }

    /// Whether an expression needs parentheses as the operand of a unary operator or of `as`.
    fn is_low_precedence(&self, expression: Node) -> bool {
        matches!(self.kind(expression), k::BINARY_EXPRESSION | k::CONDITIONAL_EXPRESSION | k::ARROW_FUNCTION | k::YIELD_EXPRESSION)
    }

    fn fix_convert_to_unknown(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        if self.is_in_js_file(self.source_file_node(fixes.file)) {
            return;
        }
        let assertion = self.fix_ancestor(fixes, start, &[k::AS_EXPRESSION, k::TYPE_ASSERTION_EXPRESSION]);
        if assertion.is_none() {
            return;
        }
        let expression = self.expression(assertion);
        let written = self.node_text(expression);
        let replaced = if self.kind(assertion) == k::AS_EXPRESSION {
            let mut text = written;
            if self.is_low_precedence(expression) {
                text = [units("("), text, units(")")].concat();
            }
            text.extend(units(" as unknown"));
            text
        } else {
            [units("<unknown>"), written].concat()
        };
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, expression, replaced);
        self.fix(fixes, tracker, "addConvertToUnknownForNonOverlappingTypes", description(d::Add_unknown_conversion_for_non_overlapping_types, &[]), out);
    }

    fn fix_add_declare(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        if !token.written || token.kind != k::IDENTIFIER {
            return;
        }
        let declaration = self.parent(token.node);
        if self.kind(declaration) != k::PROPERTY_DECLARATION {
            return;
        }
        let at = self.fix_start(declaration);
        let mut tracker = Tracker::default();
        tracker.changes.push((declaration.file, at, at, units("declare ")));
        self.fix(fixes, tracker, "addMissingDeclareProperty", description(d::Prefix_with_declare, &[]), out);
    }

    fn fix_call_decorator(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let decorator = self.fix_ancestor(fixes, start, &[k::DECORATOR]);
        if decorator.is_none() {
            return;
        }
        let expression = self.expression(decorator);
        let mut replaced = self.node_text(expression);
        replaced.extend(units("()"));
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, expression, replaced);
        self.fix(fixes, tracker, "addMissingInvocationForDecorator", description(d::Call_decorator_expression, &[]), out);
    }

    fn fix_wrap_decorator(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let decorator = self.fix_ancestor(fixes, start, &[k::DECORATOR]);
        if decorator.is_none() {
            return;
        }
        let expression = self.expression(decorator);
        let replaced = [units("("), self.node_text(expression), units(")")].concat();
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, expression, replaced);
        self.fix(fixes, tracker, "wrapDecoratorInParentheses", description(d::Wrap_in_parentheses, &[]), out);
    }

    fn fix_nameless_parameter(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let parameter = self.token_parent(token);
        if self.kind(parameter) != k::PARAMETER || self.type_node(parameter).is_some() {
            return;
        }
        let function = self.parent(parameter);
        let Some(index) = self.parameters_of(function).iter().position(|&p| p == parameter) else { return };
        // A name followed by `[]`, parsed as binding patterns, is left out.
        let name = self.name(parameter);
        if self.kind(name) != k::IDENTIFIER {
            return;
        }
        let after = chars::skip_trivia(self.source(name), self.end(name) as usize);
        if self.source(name).get(after) == Some(&u16::from(b'[')) {
            return;
        }
        if !self.elements(parameter, F::Modifiers).is_empty() || self.initializer(parameter).is_some() {
            return;
        }
        let written = self.source(parameter)[self.fix_start(parameter) as usize..self.end(name) as usize].to_vec();
        let rest = written.starts_with(&units("..."));
        let optional = self.child(parameter, F::QuestionToken).is_some();
        let mut replaced = units(if rest { "..." } else { "" });
        replaced.extend(units(&format!("arg{index}")));
        if optional {
            replaced.push(u16::from(b'?'));
        }
        replaced.extend(units(": "));
        replaced.extend(self.text_u16(name));
        if rest {
            replaced.extend(units("[]"));
        }
        let mut tracker = Tracker::default();
        let from = self.fix_start(parameter);
        tracker.changes.push((parameter.file, from, self.end(name), replaced));
        self.fix(fixes, tracker, "addNameToNamelessParameter", description(d::Add_parameter_name, &[]), out);
    }

    fn fix_indexed_access_type(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let qualified = self.fix_ancestor(fixes, start, &[k::QUALIFIED_NAME]);
        if qualified.is_none() {
            return;
        }
        let (left, right) = (self.child(qualified, F::Left), self.child(qualified, F::Right));
        if self.kind(left) != k::IDENTIFIER {
            return;
        }
        let mut replaced = self.text_u16(left).to_vec();
        replaced.extend(units("["));
        replaced.extend(units(&serde_quote(self.text_u16(right))));
        replaced.extend(units("]"));
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, qualified, replaced.clone());
        self.fix(fixes, tracker, "correctQualifiedNameToIndexedAccessType", description(d::Rewrite_as_the_indexed_access_type_0, &[&replaced]), out);
    }

    fn fix_override_modifier(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32, out: &mut Vec<CodeFix>) {
        let javascript = self.is_in_js_file(self.source_file_node(fixes.file));
        let token = self.token_for(fixes, start);
        let mut element = token.node;
        loop {
            if element.is_none() || self.is_class_like(element) {
                return;
            }
            let found = match self.kind(element) {
                k::CONSTRUCTOR | k::PROPERTY_DECLARATION | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => true,
                k::PARAMETER => self.kind(self.parent(element)) == k::CONSTRUCTOR && !self.elements(element, F::Modifiers).is_empty(),
                _ => false,
            };
            if found {
                break;
            }
            element = self.parent(element);
        }
        let modifiers = self.elements(element, F::Modifiers);
        let of = |c: &Self, kinds: &[u16]| modifiers.iter().copied().find(|&m| kinds.contains(&c.kind(m)));
        let mut tracker = Tracker::default();
        let remove = code == d::This_member_cannot_have_an_override_modifier_because_it_is_not_declared_in_the_base_class_0.code
            || code == d::This_member_cannot_have_an_override_modifier_because_its_containing_class_0_does_not_extend_another_class.code
            || code == d::This_member_cannot_have_a_JSDoc_comment_with_an_override_tag_because_it_is_not_declared_in_the_base_class_0.code
            || code == d::This_member_cannot_have_a_JSDoc_comment_with_an_override_tag_because_its_containing_class_0_does_not_extend_another_class.code;
        if javascript {
            // JavaScript says it with a tag.
            if code == d::This_member_must_have_a_JSDoc_comment_with_an_override_tag_because_it_overrides_a_member_in_the_base_class_0.code
                || code == d::This_parameter_property_must_have_a_JSDoc_comment_with_an_override_tag_because_it_overrides_a_member_in_the_base_class_0.code
            {
                let tag = super::jsdoc_fixes::DocTag::simple(k::JS_DOC_OVERRIDE_TAG, "@override");
                self.insert_jsdoc(fixes, &mut tracker, element, vec![tag]);
                self.fix_if_changed(fixes, tracker, "fixOverrideModifier", description(d::Add_override_modifier, &[]), out);
            } else {
                let overrides: Vec<u32> = self
                    .js_docs(element)
                    .into_iter()
                    .flat_map(|doc| self.elements(doc, F::Tags))
                    .filter(|&tag| self.kind(tag) == k::JS_DOC_OVERRIDE_TAG)
                    .map(|tag| tag.id)
                    .collect();
                self.keep_doc_tags(fixes, &mut tracker, element, |id| !overrides.contains(&id));
                self.fix_if_changed(fixes, tracker, "fixOverrideModifier", description(d::Remove_override_modifier, &[]), out);
            }
            return;
        }
        if remove {
            let Some(modifier) = of(self, &[k::OVERRIDE_KEYWORD]) else { return };
            let text = self.source(modifier);
            let end = skip_trivia_ex(text, self.end(modifier) as usize, true, false, false) as u32;
            let pos = self.fix_start(modifier);
            self.delete_range(&mut tracker, modifier.file, pos, end);
            self.fix(fixes, tracker, "fixOverrideModifier", description(d::Remove_override_modifier, &[]), out);
            return;
        }
        let before = of(self, &[k::ABSTRACT_KEYWORD])
            .or_else(|| of(self, &[k::STATIC_KEYWORD]))
            .or_else(|| of(self, &[k::PUBLIC_KEYWORD, k::PRIVATE_KEYWORD, k::PROTECTED_KEYWORD]));
        let (at, text) = match before {
            Some(modifier) => (self.end(modifier), " override"),
            None => {
                let decorator = modifiers.iter().copied().rev().find(|&m| self.kind(m) == k::DECORATOR);
                let at = match decorator {
                    Some(decorator) => chars::skip_trivia(self.source(decorator), self.end(decorator) as usize) as u32,
                    None => self.fix_start(element),
                };
                (at, "override ")
            }
        };
        tracker.changes.push((element.file, at, at, units(text)));
        self.fix(fixes, tracker, "fixOverrideModifier", description(d::Add_override_modifier, &[]), out);
    }

    fn fix_index_signature_access(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let access = self.token_parent(token);
        if self.kind(access) != k::PROPERTY_ACCESS_EXPRESSION {
            return;
        }
        let (expression, name) = (self.expression(access), self.name(access));
        let mut replaced = self.node_text(expression);
        if self.child(access, F::QuestionDotToken).is_some() {
            replaced.extend(units("?."));
        }
        replaced.push(u16::from(b'['));
        replaced.extend(units(&serde_quote(self.text_u16(name))));
        replaced.push(u16::from(b']'));
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, access, replaced);
        self.fix(fixes, tracker, "fixNoPropertyAccessFromIndexSignature", description(d::Use_element_access_for_0, &[&self.text_u16(name).to_vec()]), out);
    }

    fn fix_named_tuple(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let member = self.fix_ancestor(fixes, start, &[k::NAMED_TUPLE_MEMBER]);
        if member.is_none() {
            return;
        }
        let mut inner = self.type_node(member);
        let (mut optional, mut rest) = (false, false);
        while matches!(self.kind(inner), k::OPTIONAL_TYPE | k::REST_TYPE | k::PARENTHESIZED_TYPE) {
            optional |= self.kind(inner) == k::OPTIONAL_TYPE;
            rest |= self.kind(inner) == k::REST_TYPE;
            inner = self.type_node(inner);
        }
        let dots = self.child(member, F::DotDotDotToken).is_some() || rest;
        let question = self.child(member, F::QuestionToken).is_some() || optional;
        let mut replaced = units(if dots { "..." } else { "" });
        let name = self.name(member);
        replaced.extend(self.text_u16(name));
        if question {
            replaced.push(u16::from(b'?'));
        }
        replaced.extend(units(": "));
        replaced.extend(self.node_text(inner));
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, member, replaced);
        self.fix(fixes, tracker, "fixIncorrectNamedTupleSyntax", description(d::Move_labeled_tuple_element_modifiers_to_labels, &[]), out);
    }

    fn fix_missing_new(&mut self, fixes: &mut Fixes<'p>, start: u32, length: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let mut node = token.node;
        while node.is_some() && self.end(node) < start + length {
            node = self.parent(node);
        }
        if node.is_none() || self.kind(node) != k::CALL_EXPRESSION {
            return;
        }
        let replaced = [units("new "), self.node_text(node)].concat();
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, node, replaced);
        self.fix(fixes, tracker, "addMissingNewOperator", description(d::Add_missing_new_operator_to_call, &[]), out);
    }

    fn fix_missing_typeof(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let import_type = self.token_parent(token);
        if token.kind != k::IMPORT_KEYWORD || self.kind(import_type) != k::IMPORT_TYPE {
            return;
        }
        let replaced = [units("typeof "), self.node_text(import_type)].concat();
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, import_type, replaced);
        self.fix(fixes, tracker, "fixAddModuleReferTypeMissingTypeof", description(d::Add_missing_typeof, &[]), out);
    }

    fn fix_expected_comma(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        if token.kind != k::SEMICOLON_TOKEN {
            return;
        }
        let parent = self.token_parent(token);
        if !matches!(self.kind(parent), k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION) {
            return;
        }
        let mut tracker = Tracker::default();
        tracker.changes.push((fixes.file, token.start, token.end, units(",")));
        self.fix(fixes, tracker, "fixExpectedComma", description(d::Change_0_to_1, &[&units(";"), &units(",")]), out);
    }

    /// The text of a type node as the printer writes it again: each member of a type literal
    /// ends with a semicolon.
    fn printed_type(&self, node: Node) -> Vec<u16> {
        let mut text = self.node_text(node);
        let start = self.fix_start(node);
        let count = self.program.files[node.file as usize].tree.nodes.len() as u32;
        let mut ends = Vec::new();
        for id in 1..count {
            let member = Node { file: node.file, id };
            let parent = self.parent(member);
            if parent.is_some()
                && self.kind(parent) == k::TYPE_LITERAL
                && self.fix_start(parent) >= start
                && self.end(parent) <= self.end(node)
                && self.kind(member) != k::JS_DOC
            {
                ends.push((self.end(member) - start) as usize);
            }
        }
        ends.sort_unstable();
        for &end in ends.iter().rev() {
            match text.get(end - 1) {
                Some(&c) if c == u16::from(b';') => {}
                Some(&c) if c == u16::from(b',') => text[end - 1] = u16::from(b';'),
                _ => text.insert(end, u16::from(b';')),
            }
        }
        text
    }

    /// `getDefaultValueFromType`, as the printer writes it.
    fn default_value_of(&mut self, t: TypeId) -> Option<Vec<u16>> {
        let flags = self.flags(t);
        if flags & tf::BOOLEAN_LITERAL != 0 {
            return Some(self.type_to_string(t));
        }
        if flags & tf::STRING_LITERAL != 0 {
            let text = self.type_to_string(t);
            // Printed with double quotes, as a new string literal is.
            return Some(text);
        }
        if flags & (tf::NUMBER_LITERAL | tf::BIG_INT_LITERAL) != 0 {
            return Some(self.type_to_string(t));
        }
        if flags & tf::UNION != 0 {
            for part in self.types_of(t) {
                if let Some(value) = self.default_value_of(part) {
                    return Some(value);
                }
            }
            return None;
        }
        let symbol = self.ty(t).symbol;
        if flags & tf::OBJECT != 0 && self.object_flags(t) & crate::generated::flags::object_flags::CLASS != 0 {
            let declaration = self.symbol(symbol).declarations.iter().copied().find(|&n| self.is_class_like(n))?;
            if self.has_modifier(declaration, crate::generated::flags::modifier_flags::ABSTRACT) {
                return None;
            }
            let constructor = self.members_of(declaration).into_iter().find(|&m| self.kind(m) == k::CONSTRUCTOR && self.body(m).is_some());
            if constructor.is_some_and(|c| !self.parameters_of(c).is_empty()) {
                return None;
            }
            return Some([units("new "), self.symbol_name(symbol)].concat());
        }
        self.is_array_like_type(t).then(|| units("[]"))
    }

    fn fix_class_initialization(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        const NAME: &str = "strictClassInitialization";
        let token = self.token_for(fixes, start);
        if !token.written || token.kind != k::IDENTIFIER {
            return;
        }
        let property = self.parent(token.node);
        if self.kind(property) != k::PROPERTY_DECLARATION {
            return;
        }
        // A type written in a JSDoc comment takes the printer's work.
        let annotation = self.type_node(property);
        if annotation.is_none() || self.is_in_js_file(property) {
            return;
        }
        let name = self.name(property);
        let name_text = self.node_text(name);
        let type_text = self.printed_type(annotation);
        let union = if matches!(self.kind(annotation), k::FUNCTION_TYPE | k::CONSTRUCTOR_TYPE | k::CONDITIONAL_TYPE) {
            [units("("), type_text.clone(), units(") | undefined")].concat()
        } else {
            [type_text.clone(), units(" | undefined")].concat()
        };
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, annotation, union);
        self.fix(fixes, tracker, NAME, description(d::Add_undefined_type_to_property_0, &[&name_text]), out);
        // The property as the printer writes it again.
        let printed = |c: &Self, mark: &str, initializer: Option<&[u16]>| {
            let mut text = Vec::new();
            for modifier in c.elements(property, F::Modifiers) {
                text.extend(c.node_text(modifier));
                // The printer puts each decorator on its own line.
                text.push(if c.kind(modifier) == k::DECORATOR { 10 } else { u16::from(b' ') });
            }
            text.extend(c.node_text(name));
            text.extend(units(mark));
            text.extend(units(": "));
            text.extend_from_slice(&type_text);
            if let Some(initializer) = initializer {
                text.extend(units(" = "));
                text.extend_from_slice(initializer);
            }
            text.push(u16::from(b';'));
            text
        };
        let whole = self.node_text(property);
        let replaced = printed(self, "!", None);
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, property, replaced);
        self.fix(fixes, tracker, NAME, description(d::Add_definite_assignment_assertion_to_property_0, &[&whole]), out);
        let t = self.get_type_from_type_node(annotation);
        let Some(value) = self.default_value_of(t) else { return };
        let mark = if self.child(property, F::QuestionToken).is_some() { "?" } else { "" };
        let replaced = printed(self, mark, Some(&value));
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, property, replaced);
        self.fix(fixes, tracker, NAME, description(d::Add_initializer_to_property_0, &[&name_text]), out);
    }

    // ---- unused declarations -----------------------------------------------------------------

    fn fix_unused_identifier(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32, out: &mut Vec<CodeFix>) {
        const NAME: &str = "unusedIdentifier";
        let token = self.token_for(fixes, start);
        let node = token.node;
        let parent = self.token_parent(token);
        // A whole `@template` tag goes from its `@` to where it ends.
        if token.written && token.kind == k::JS_DOC_TEMPLATE_TAG {
            let mut tracker = Tracker::default();
            let from = ferroedit_ts_syntax::chars::skip_trivia(fixes.text, self.pos(node) as usize) as u32;
            tracker.changes.push((fixes.file, from, self.end(node), Vec::new()));
            self.fix(fixes, tracker, NAME, description(d::Remove_template_tag, &[]), out);
            return;
        }
        if token.kind == k::LESS_THAN_TOKEN {
            let mut tracker = Tracker::default();
            tracker.deleted.push(Deleted::TypeParameters(parent));
            self.fix(fixes, tracker, NAME, description(d::Remove_type_parameters, &[]), out);
            return;
        }
        if token.kind == k::IMPORT_KEYWORD && self.kind(parent) == k::IMPORT_DECLARATION {
            let specifier = self.child(parent, F::ModuleSpecifier);
            let shown = if self.kind(specifier) == k::STRING_LITERAL { self.text_u16(specifier).to_vec() } else { self.node_text(specifier) };
            let mut tracker = Tracker::default();
            tracker.deleted.push(Deleted::Node(parent));
            self.fix(fixes, tracker, NAME, description(d::Remove_import_from_0, &[&shown]), out);
            return;
        }
        let written_token = self.source(node)[token.start as usize..token.end as usize].to_vec();
        let is_import = token.kind == k::IMPORT_KEYWORD
            || token.kind == k::IDENTIFIER && matches!(self.kind(parent), k::IMPORT_SPECIFIER | k::IMPORT_CLAUSE);
        if is_import {
            let mut tracker = Tracker::default();
            self.try_delete_declaration(fixes, &mut tracker, token);
            let changes = self.finish(fixes, tracker);
            if !changes.is_empty() {
                out.push(CodeFix { fix_name: NAME, description: description(d::Remove_unused_declaration_for_Colon_0, &[&written_token]), changes, install: None });
                return;
            }
        }
        if matches!(self.kind(parent), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
            let holder = self.parent(parent);
            if self.kind(holder) == k::PARAMETER {
                let elements: Vec<Node> = self.elements(parent, F::Elements).into_iter().filter(|&e| self.kind(e) != k::OMITTED_EXPRESSION).collect();
                let message = if elements.len() > 1 { d::Remove_unused_declarations_for_Colon_0 } else { d::Remove_unused_declaration_for_Colon_0 };
                let mut names = Vec::new();
                for (i, &e) in elements.iter().enumerate() {
                    if i > 0 {
                        names.extend(units(", "));
                    }
                    names.extend(self.node_text(e));
                }
                let mut tracker = Tracker::default();
                tracker.deleted.extend(elements.iter().map(|&e| Deleted::Node(e)));
                self.fix(fixes, tracker, NAME, description(message, &[&names]), out);
                return;
            }
            let mut tracker = Tracker::default();
            let initializer = if self.kind(holder) == k::VARIABLE_DECLARATION { self.initializer(holder) } else { Node::NONE };
            if initializer.is_some() && matches!(self.kind(initializer), k::CALL_EXPRESSION | k::NEW_EXPRESSION | k::TAGGED_TEMPLATE_EXPRESSION | k::DECORATOR) {
                // The call stays. Alone in its list it takes the list's place; printing it
                // any other way takes the printer's work, which is left out.
                let list = self.parent(holder);
                let text = self.node_text(initializer);
                if self.kind(list) != k::VARIABLE_DECLARATION_LIST || self.elements(list, F::Declarations).len() != 1 || text.contains(&10) {
                    return;
                }
                self.replace_text(&mut tracker, list, text);
                self.fix(fixes, tracker, NAME, description(d::Remove_unused_destructuring_declaration, &[]), out);
                return;
            }
            tracker.deleted.push(Deleted::Node(holder));
            self.fix(fixes, tracker, NAME, description(d::Remove_unused_destructuring_declaration, &[]), out);
            return;
        }
        if self.kind(parent) == k::VARIABLE_DECLARATION_LIST && token.start == self.fix_start(parent) {
            let statement = self.parent(parent);
            let mut tracker = Tracker::default();
            tracker.deleted.push(Deleted::Node(if self.kind(statement) == k::VARIABLE_STATEMENT { statement } else { parent }));
            self.fix(fixes, tracker, NAME, description(d::Remove_variable_statement, &[]), out);
            return;
        }
        if token.kind == k::IDENTIFIER && self.kind(parent) == k::FUNCTION_DECLARATION {
            let symbol = self.node_symbol(parent);
            let mut tracker = Tracker::default();
            if symbol != 0 {
                tracker.deleted.extend(self.symbol(symbol).declarations.iter().map(|&n| Deleted::Node(n)));
            }
            self.fix(fixes, tracker, NAME, description(d::Remove_unused_declaration_for_Colon_0, &[&written_token]), out);
            return;
        }
        if token.kind == k::INFER_KEYWORD {
            let name = self.name(self.child(parent, F::TypeParameter));
            let name = self.text_u16(name).to_vec();
            let mut tracker = Tracker::default();
            self.replace(&mut tracker, parent, units("unknown"));
            self.fix(fixes, tracker, NAME, description(d::Replace_infer_0_with_unknown, &[&name]), out);
        } else {
            let mut tracker = Tracker::default();
            self.try_delete_declaration(fixes, &mut tracker, token);
            let changes = self.finish(fixes, tracker);
            if !changes.is_empty() {
                let shown = if self.kind(parent) == k::COMPUTED_PROPERTY_NAME { self.node_text(parent) } else { written_token.clone() };
                out.push(CodeFix { fix_name: NAME, description: description(d::Remove_unused_declaration_for_Colon_0, &[&shown]), changes, install: None });
            }
        }
        if code == d::Property_0_is_declared_but_its_value_is_never_read.code {
            return;
        }
        let mut named = if token.written { token.node } else { Node::NONE };
        if token.kind == k::INFER_KEYWORD {
            named = self.name(self.child(parent, F::TypeParameter));
        }
        if named.is_none() || self.kind(named) != k::IDENTIFIER || !self.can_prefix(named) {
            return;
        }
        let mut replaced = units("_");
        replaced.extend(self.text_u16(named));
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, named, replaced);
        let holder = self.parent(named);
        if self.kind(holder) == k::PARAMETER {
            let tags = u::js_doc_parameter_tags(self.tree(holder), holder.id);
            for tag in tags {
                let tag = self.at(holder, tag);
                let name = self.name(tag);
                if name.is_some() && self.kind(name) == k::IDENTIFIER {
                    let mut replaced = units("_");
                    replaced.extend(self.text_u16(name));
                    self.replace(&mut tracker, name, replaced);
                }
            }
        }
        let shown = if token.kind == k::INFER_KEYWORD { written_token } else { self.node_text(named) };
        self.fix_if_changed(fixes, tracker, NAME, description(d::Prefix_0_with_an_underscore, &[&shown]), out);
    }

    fn can_prefix(&self, name: Node) -> bool {
        let parent = self.parent(name);
        match self.kind(parent) {
            k::PARAMETER | k::TYPE_PARAMETER => true,
            k::VARIABLE_DECLARATION => {
                matches!(self.kind(self.parent(self.parent(parent))), k::FOR_OF_STATEMENT | k::FOR_IN_STATEMENT)
            }
            _ => false,
        }
    }

    /// The identifiers of the file that name `symbol`, other than `definition`.
    fn references_of(&mut self, symbol: SymbolId, definition: Node) -> Vec<Node> {
        let text = self.text_u16(definition).to_vec();
        let file = definition.file;
        let count = self.program.files[file as usize].tree.nodes.len() as u32;
        let mut found = Vec::new();
        for id in 1..count {
            let n = Node { file, id };
            if n == definition || self.kind(n) != k::IDENTIFIER || self.parent(n).is_none() || self.text_u16(n) != text.as_slice() {
                continue;
            }
            let parent = self.parent(n);
            let other = self.get_symbol_at_location(n);
            let matched = other == symbol
                || self.kind(parent) == k::SHORTHAND_PROPERTY_ASSIGNMENT && self.shorthand_value_symbol(parent) == symbol;
            if matched {
                found.push(n);
            }
        }
        found
    }

    fn is_referenced_in_file(&mut self, name: Node) -> bool {
        let symbol = self.get_symbol_at_location(name);
        symbol != 0 && !self.references_of(symbol, name).is_empty()
    }

    fn try_delete_declaration(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, token: Token) {
        let node = token.node;
        let parent = self.token_parent(token);
        if self.kind(parent) == k::PARAMETER {
            self.try_delete_parameter(tracker, parent);
        } else {
            let target = if self.kind(parent) == k::IMPORT_CLAUSE && token.written {
                node
            } else if self.kind(parent) == k::COMPUTED_PROPERTY_NAME {
                self.parent(parent)
            } else {
                parent
            };
            if target.is_some() && self.kind(target) != k::SOURCE_FILE {
                tracker.deleted.push(Deleted::Node(target));
            }
        }
        if token.written && token.kind == k::IDENTIFIER {
            let symbol = self.get_symbol_at_location(node);
            if symbol == 0 {
                return;
            }
            for reference in self.references_of(symbol, node) {
                let mut r = reference;
                if self.kind(self.parent(r)) == k::PROPERTY_ACCESS_EXPRESSION && self.name(self.parent(r)) == r {
                    r = self.parent(r);
                }
                let above = self.parent(r);
                let writes = self.kind(above) == k::BINARY_EXPRESSION && self.child(above, F::Left) == r
                    || matches!(self.kind(above), k::POSTFIX_UNARY_EXPRESSION | k::PREFIX_UNARY_EXPRESSION)
                        && self.child(above, F::Operand) == r;
                if writes && self.kind(self.parent(above)) == k::EXPRESSION_STATEMENT {
                    tracker.deleted.push(Deleted::Node(self.parent(above)));
                }
            }
        }
        let _ = fixes;
    }

    fn try_delete_parameter(&mut self, tracker: &mut Tracker, parameter: Node) {
        if !self.may_delete_parameter(parameter) {
            return;
        }
        let name = self.name(parameter);
        let modifiers: Vec<Node> = self.elements(parameter, F::Modifiers).into_iter().filter(|&m| self.kind(m) != k::DECORATOR).collect();
        if !self.elements(parameter, F::Modifiers).is_empty() && (self.kind(name) != k::IDENTIFIER || self.is_referenced_in_file(name)) {
            for modifier in modifiers {
                let text = self.source(modifier);
                let end = skip_trivia_ex(text, self.end(modifier) as usize, true, false, false) as u32;
                let pos = self.fix_start(modifier);
                self.delete_range(tracker, modifier.file, pos, end);
            }
        } else if self.initializer(parameter).is_none() && self.is_not_provided_arguments(parameter) {
            tracker.deleted.push(Deleted::Node(parameter));
        }
    }

    /// Whether no call of the parameter's function passes it an argument.
    fn is_not_provided_arguments(&mut self, parameter: Node) -> bool {
        let function = self.parent(parameter);
        let index = self.parameters_of(function).iter().position(|&p| p == parameter).unwrap_or(0);
        let name = self.name(function);
        if name.is_none() || self.kind(name) != k::IDENTIFIER {
            return true;
        }
        let symbol = self.get_symbol_at_location(name);
        let text = self.text_u16(name).to_vec();
        let files: Vec<u32> = (0..self.program.files.len() as u32).collect();
        for file in files {
            let count = self.program.files[file as usize].tree.nodes.len() as u32;
            for id in 1..count {
                let n = Node { file, id };
                if n == name || self.kind(n) != k::IDENTIFIER || self.parent(n).is_none() || self.text_u16(n) != text.as_slice() {
                    continue;
                }
                let mut called = n;
                if self.kind(self.parent(called)) == k::PROPERTY_ACCESS_EXPRESSION && self.name(self.parent(called)) == called {
                    called = self.parent(called);
                }
                let call = self.parent(called);
                let call = (self.kind(call) == k::CALL_EXPRESSION && self.expression(call) == called).then_some(call);
                let referenced = self.get_symbol_at_location(n);
                if referenced != 0 && self.root_symbols(referenced).contains(&symbol) {
                    let passes = match call {
                        None => true,
                        Some(call) => self.elements(call, F::Arguments).len() > index,
                    };
                    if passes {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn may_delete_parameter(&mut self, parameter: Node) -> bool {
        let function = self.parent(parameter);
        let parameters = self.parameters_of(function);
        let index = parameters.iter().position(|&p| p == parameter).unwrap_or(0);
        let last = index + 1 == parameters.len();
        match self.kind(function) {
            k::METHOD_DECLARATION | k::CONSTRUCTOR => !self.passed_through_heritage(function, index),
            k::FUNCTION_DECLARATION => {
                let name = self.name(function);
                if name.is_some() {
                    let symbol = self.get_symbol_at_location(name);
                    let callback = symbol != 0
                        && self.references_of(symbol, name).into_iter().any(|r| {
                            let above = self.parent(r);
                            self.kind(above) == k::CALL_EXPRESSION && self.elements(above, F::Arguments).contains(&r)
                        });
                    if callback {
                        return last;
                    }
                }
                true
            }
            k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION => last,
            k::SET_ACCESSOR => false,
            k::GET_ACCESSOR => true,
            _ => false,
        }
    }

    /// The classes and interfaces a declaration extends or implements, at any depth.
    fn ancestors(&mut self, declaration: Node, seen: &mut Vec<Node>) {
        let mut types = self.heritage_types(declaration, k::EXTENDS_KEYWORD).unwrap_or_default();
        types.extend(self.heritage_types(declaration, k::IMPLEMENTS_KEYWORD).unwrap_or_default());
        for reference in types {
            let expression = self.expression(reference);
            let mut symbol = self.resolve_entity_name(expression, sf::VALUE | sf::TYPE | sf::ALIAS, true, false, Node::NONE);
            if symbol != 0 && self.symbol(symbol).flags & sf::ALIAS != 0 {
                symbol = self.resolve_alias(symbol);
            }
            if symbol == 0 {
                continue;
            }
            for d in self.symbol(symbol).declarations.clone() {
                if (self.is_class_like(d) || self.kind(d) == k::INTERFACE_DECLARATION) && !seen.contains(&d) {
                    seen.push(d);
                    self.ancestors(d, seen);
                }
            }
        }
    }

    /// Whether the method is called or overridden with the argument elsewhere in its hierarchy.
    fn passed_through_heritage(&mut self, function: Node, index: usize) -> bool {
        let holder = self.parent(function);
        let constructor = self.kind(function) == k::CONSTRUCTOR;
        let name = if constructor || self.name(function).is_none() { Vec::new() } else { self.node_text(self.name(function)) };
        let takes = |c: &Self, m: Node| {
            matches!(c.kind(m), k::METHOD_DECLARATION | k::METHOD_SIGNATURE)
                && m != function
                && c.name(m).is_some()
                && c.node_text(c.name(m)) == name
                && c.parameters_of(m).len() > index
        };
        if self.kind(holder) == k::OBJECT_LITERAL_EXPRESSION {
            let Some(contextual) = self.get_contextual_type(holder, 0) else { return false };
            let atom = self.text(self.name(function));
            let property = self.get_property_of_type(contextual, atom);
            return property != 0 && self.symbol(property).declarations.clone().into_iter().any(|m| takes(self, m));
        }
        if !self.is_class_like(holder) {
            return false;
        }
        let mut related = Vec::new();
        self.ancestors(holder, &mut related);
        for file in 0..self.program.files.len() as u32 {
            if self.program.files[file as usize].file_name.ends_with(".d.ts") {
                continue;
            }
            let count = self.program.files[file as usize].tree.nodes.len() as u32;
            for id in 1..count {
                let n = Node { file, id };
                if self.kind(n) == k::SUPER_KEYWORD && self.parent(n).is_some() {
                    let mut called = n;
                    if !constructor {
                        let access = self.parent(n);
                        if self.kind(access) != k::PROPERTY_ACCESS_EXPRESSION || self.node_text(self.name(access)) != name {
                            continue;
                        }
                        called = access;
                    }
                    let call = self.parent(called);
                    if self.kind(call) == k::CALL_EXPRESSION && self.expression(call) == called && self.elements(call, F::Arguments).len() > index {
                        return true;
                    }
                }
                if !constructor && self.parent(n).is_some() && self.is_class_like(n) && n != holder {
                    let mut above = Vec::new();
                    self.ancestors(n, &mut above);
                    if above.contains(&holder) {
                        related.push(n);
                    }
                }
            }
        }
        !constructor && related.into_iter().any(|c| self.members_of(c).into_iter().any(|m| takes(self, m)))
    }
}

/// `JSON.stringify` of a property name.
fn serde_quote(text: &[u16]) -> String {
    let mut out = String::from("\"");
    for c in String::from_utf16_lossy(text).chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
