//! `fixClassIncorrectlyImplementsInterface` and `fixClassDoesntImplementInheritedAbstractMember`:
//! the members a class lacks.

use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::data::*;
use super::member_fixes::{Line, MISSING_NAME};
use super::Checker;
use crate::generated::flags::{modifier_flags as mf, signature_flags as sg, symbol_flags as sf, type_flags as tf};
use ferroedit_ts_syntax::ast::flags as node_flags;

/// A new member: its lines.
type Member = Vec<Line>;

/// The codes the two fixes answer: whether it is for an interface.
pub(crate) fn answers(code: u32) -> Option<bool> {
    let implements = [
        d::Class_0_incorrectly_implements_interface_1,
        d::Class_0_incorrectly_implements_class_1_Did_you_mean_to_extend_1_and_inherit_its_members_as_a_subclass,
    ];
    let inherited = [
        d::Non_abstract_class_expression_does_not_implement_inherited_abstract_member_0_from_class_1,
        d::Non_abstract_class_0_does_not_implement_inherited_abstract_member_1_from_class_2,
        d::Non_abstract_class_0_is_missing_implementations_for_the_following_members_of_1_Colon_2,
        d::Non_abstract_class_0_is_missing_implementations_for_the_following_members_of_1_Colon_2_and_3_more,
        d::Non_abstract_class_expression_is_missing_implementations_for_the_following_members_of_0_Colon_1,
        d::Non_abstract_class_expression_is_missing_implementations_for_the_following_members_of_0_Colon_1_and_2_more,
    ];
    if implements.iter().any(|m| m.code == code) {
        Some(true)
    } else if inherited.iter().any(|m| m.code == code) {
        Some(false)
    } else {
        None
    }
}

impl<'p> Checker<'p> {
    pub(crate) fn fix_class_members(&mut self, fixes: &mut Fixes<'p>, start: u32, implements: bool, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let mut class = if token.written { self.parent(token.node) } else { token.node };
        while class.is_some() && !matches!(self.kind(class), k::CLASS_DECLARATION | k::CLASS_EXPRESSION) {
            class = self.parent(class);
        }
        if class.is_none() {
            return;
        }
        if implements {
            self.fix_implements(fixes, class, out);
        } else {
            self.fix_abstract(fixes, class, out);
        }
    }

    /// The types a class's heritage clause of one keyword names.
    fn heritage(&self, class: Node, keyword: u16) -> Vec<Node> {
        self.elements(class, F::HeritageClauses)
            .into_iter()
            .filter(|&clause| self.tree(clause).node(clause.id).aux == u32::from(keyword))
            .flat_map(|clause| self.elements(clause, F::Types))
            .collect()
    }

    fn is_private_member(&self, symbol: SymbolId) -> bool {
        let declaration = self.symbol(symbol).value_declaration;
        declaration.is_some() && self.has_modifier(declaration, mf::PRIVATE)
    }

    fn fix_implements(&mut self, fixes: &mut Fixes<'p>, class: Node, out: &mut Vec<CodeFix>) {
        for implemented in self.heritage(class, k::IMPLEMENTS_KEYWORD) {
            let inherited: Vec<u32> = match self.heritage(class, k::EXTENDS_KEYWORD).first() {
                Some(&base) => {
                    let t = self.get_type_of_node(base);
                    let properties = self.get_properties_of_type(t).to_vec();
                    properties.into_iter().filter(|&p| !self.is_private_member(p)).map(|p| self.symbol(p).name).collect()
                }
                None => Vec::new(),
            };
            let implemented_type = self.get_type_of_node(implemented);
            let missing: Vec<SymbolId> = self
                .get_properties_of_type(implemented_type)
                .to_vec()
                .into_iter()
                .filter(|&p| !self.is_private_member(p) && !inherited.contains(&self.symbol(p).name))
                .collect();
            let class_type = self.get_type_of_node(class);
            let mut members = Vec::new();
            for key in [self.intrinsics.number, self.intrinsics.string] {
                if self.get_index_info_of_type(class_type, key).is_some() {
                    continue;
                }
                let Some(info) = self.get_index_info_of_type(implemented_type, key) else { continue };
                let (key_type, value, readonly, declaration) = {
                    let info = &self.index_infos[info as usize];
                    (info.key_type, info.type_, info.is_readonly, info.declaration)
                };
                let name = if declaration.is_some() {
                    self.elements(declaration, F::Parameters).first().map(|&p| self.node_text(self.name(p)))
                } else {
                    None
                };
                let mut line = if readonly { units("readonly ") } else { Vec::new() };
                line.push(u16::from(b'['));
                line.extend(name.unwrap_or_else(|| units("x")));
                line.extend(units(": "));
                line.extend(self.type_to_node_string_in(key_type, class));
                line.extend(units("]: "));
                line.extend(self.type_to_node_string_in(value, class));
                line.push(u16::from(b';'));
                members.push(vec![(0, line)]);
            }
            let mut symbols = Vec::new();
            if !self.collecting_imports(&mut symbols, |c| c.missing_members(fixes, class, &missing, &mut members)) {
                continue;
            }
            if members.is_empty() {
                continue;
            }
            let mut tracker = Tracker::default();
            let constructor = self.elements(class, F::Members).into_iter().find(|&m| self.kind(m) == k::CONSTRUCTOR);
            match constructor {
                Some(constructor) => {
                    for member in &members {
                        self.insert_after_member(fixes, &mut tracker, constructor, member);
                    }
                }
                None => self.insert_members_at_start(fixes, &mut tracker, class, &members),
            }
            self.write_imports(fixes, &mut tracker, &symbols);
            let written = self.node_text(implemented);
            self.fix_if_changed(fixes, tracker, "fixClassIncorrectlyImplementsInterface", description(d::Implement_interface_0, &[&written]), out);
        }
    }

    fn fix_abstract(&mut self, fixes: &mut Fixes<'p>, class: Node, out: &mut Vec<CodeFix>) {
        let Some(&base) = self.heritage(class, k::EXTENDS_KEYWORD).first() else { return };
        let base_type = self.get_type_of_node(base);
        let missing: Vec<SymbolId> = self
            .get_properties_of_type(base_type)
            .to_vec()
            .into_iter()
            .filter(|&p| {
                let first = self.symbol(p).declarations.first().copied();
                first.is_some_and(|n| !self.has_modifier(n, mf::PRIVATE) && self.has_modifier(n, mf::ABSTRACT))
            })
            .collect();
        let mut members = Vec::new();
        let mut symbols = Vec::new();
        if !self.collecting_imports(&mut symbols, |c| c.missing_members(fixes, class, &missing, &mut members)) || members.is_empty() {
            return;
        }
        let mut tracker = Tracker::default();
        self.insert_members_at_start(fixes, &mut tracker, class, &members);
        self.write_imports(fixes, &mut tracker, &symbols);
        self.fix_if_changed(fixes, tracker, "fixClassDoesntImplementInheritedAbstractMember", description(d::Implement_inherited_abstract_class, &[]), out);
    }

    /// `createMissingMemberNodes`; `false` where a member needs what is not ported.
    fn missing_members(&mut self, fixes: &Fixes, class: Node, symbols: &[SymbolId], out: &mut Vec<Member>) -> bool {
        let class_symbol = self.get_symbol_of_declaration(class);
        let own = self.symbol(class_symbol).members;
        for &symbol in symbols {
            let name = self.symbol(symbol).name;
            if own != 0 && self.tables[own as usize].entries.contains_key(&name) {
                continue;
            }
            if !self.member_of_symbol(fixes, class, symbol, out) {
                return false;
            }
        }
        true
    }

    /// `addNewNodeForMemberSymbol`
    fn member_of_symbol(&mut self, fixes: &Fixes, class: Node, symbol: SymbolId, out: &mut Vec<Member>) -> bool {
        let declarations = self.symbol(symbol).declarations.clone();
        let declaration = declarations.first().copied();
        let kind = declaration.map_or(k::PROPERTY_SIGNATURE, |n| self.kind(n));
        let name = match declaration {
            Some(n) if self.name(n).is_some() => self.node_text(self.name(n)),
            _ => self.symbol_name(symbol),
        };
        let mut modifiers = Vec::new();
        if let Some(n) = declaration {
            if self.has_modifier(n, mf::PUBLIC) {
                modifiers.extend(units("public "));
            } else if self.has_modifier(n, mf::PROTECTED) {
                modifiers.extend(units("protected "));
            }
            if self.has_modifier(n, mf::STATIC) {
                modifiers.extend(units("static "));
            }
            if self.program.options.no_implicit_override && self.has_modifier(n, mf::ABSTRACT) {
                modifiers.extend(units("override "));
            }
        }
        let t = self.get_type_of_symbol_at_location(symbol, class);
        let t = self.get_widened_type(t);
        let optional = self.symbol(symbol).flags & sf::OPTIONAL != 0;
        // A member of an ambient class has no body.
        let ambient = self.node_flags(class) & node_flags::AMBIENT != 0;
        match kind {
            k::PROPERTY_SIGNATURE | k::PROPERTY_DECLARATION => {
                let printed = self.type_to_node_string_in(t, class);
                let mut line = modifiers;
                line.extend(name);
                if optional {
                    line.push(u16::from(b'?'));
                }
                line.extend(units(": "));
                line.extend(printed);
                line.push(u16::from(b';'));
                out.push(vec![(0, line)]);
            }
            k::GET_ACCESSOR | k::SET_ACCESSOR => {
                let printed = self.type_to_node_string_in(t, class);
                for &accessor in &declarations {
                    let header = if self.kind(accessor) == k::GET_ACCESSOR {
                        [modifiers.clone(), units("get "), name.clone(), units("(): "), printed.clone()].concat()
                    } else if self.kind(accessor) == k::SET_ACCESSOR {
                        let parameter = self.elements(accessor, F::Parameters).first().map(|&p| self.name(p));
                        let parameter = match parameter {
                            Some(p) if self.kind(p) == k::IDENTIFIER => self.text_u16(p).to_vec(),
                            _ => units("arg0"),
                        };
                        [modifiers.clone(), units("set "), name.clone(), units("("), parameter, units(": "), printed.clone(), units(")")].concat()
                    } else {
                        continue;
                    };
                    out.push(self.member_body(fixes, header, ambient));
                }
            }
            k::METHOD_SIGNATURE | k::METHOD_DECLARATION => {
                let mut signatures = Vec::new();
                if self.ty(t).flags & tf::UNION != 0 {
                    for part in self.types_of(t) {
                        signatures.extend(self.get_signatures_of_type(part, false).iter().copied());
                    }
                } else {
                    signatures.extend(self.get_signatures_of_type(t, false).iter().copied());
                }
                let Some(&first) = signatures.first() else { return true };
                let mut named = modifiers;
                named.extend(name);
                if optional {
                    named.push(u16::from(b'?'));
                }
                if declarations.len() == 1 {
                    let header = [named, self.signature_header(first, class)].concat();
                    out.push(self.member_body(fixes, header, ambient));
                    return true;
                }
                // Each overload written outside an ambient context, then the one that
                // implements them.
                for &signature in &signatures {
                    let declared = self.signatures[signature as usize].declaration;
                    if declared.is_some() && self.node_flags(declared) & node_flags::AMBIENT != 0 {
                        continue;
                    }
                    let mut line = [named.clone(), self.signature_header(signature, class)].concat();
                    line.push(u16::from(b';'));
                    out.push(vec![(0, line)]);
                }
                if !ambient {
                    let header = if declarations.len() > signatures.len() {
                        let last = declarations[declarations.len() - 1];
                        let signature = self.get_signature_from_declaration(last);
                        self.signature_header(signature, class)
                    } else {
                        self.implementing_header(&signatures, class)
                    };
                    out.push(self.stub(fixes, [named, header].concat(), "Method not implemented."));
                }
            }
            _ => {}
        }
        true
    }

    /// A member with a body that throws, or none in an ambient class.
    fn member_body(&self, fixes: &Fixes, mut header: Vec<u16>, ambient: bool) -> Member {
        if ambient {
            header.push(u16::from(b';'));
            vec![(0, header)]
        } else {
            self.stub(fixes, header, "Method not implemented.")
        }
    }

    /// `createMethodImplementingSignatures`: one parameter list and return type that every
    /// overload is assignable to.
    fn implementing_header(&mut self, signatures: &[SignatureId], context: Node) -> Vec<u16> {
        let has_rest = |c: &Self, s: SignatureId| c.signatures[s as usize].flags & sg::HAS_REST_PARAMETER != 0;
        let mut longest = signatures[0];
        let mut minimum = self.signatures[longest as usize].min_argument_count as usize;
        let mut some_rest = false;
        for &signature in signatures {
            minimum = minimum.min(self.signatures[signature as usize].min_argument_count as usize);
            some_rest |= has_rest(self, signature);
            if self.signatures[signature as usize].parameters.len() >= self.signatures[longest as usize].parameters.len()
                && (!has_rest(self, signature) || has_rest(self, longest))
            {
                longest = signature;
            }
        }
        let parameters = self.signatures[longest as usize].parameters.clone();
        let count = parameters.len() - usize::from(has_rest(self, longest));
        let names: Vec<Vec<u16>> = parameters.iter().map(|&p| self.symbol_name(p)).collect();
        let mut printed: Vec<Vec<u16>> = Vec::new();
        for i in 0..count {
            let name = match names.get(i) {
                Some(n) if !n.is_empty() => n.clone(),
                _ => units(&format!("arg{i}")),
            };
            let repeated = names[..i].iter().filter(|&n| *n == name).count();
            let mut text = name;
            if repeated > 0 {
                text.extend(units(&repeated.to_string()));
            }
            if i >= minimum {
                text.push(u16::from(b'?'));
            }
            text.extend(units(": unknown"));
            printed.push(text);
        }
        if some_rest {
            let name = match names.get(count) {
                Some(n) if !n.is_empty() => n.clone(),
                _ => units("rest"),
            };
            let mut text = [units("..."), name].concat();
            if count >= minimum {
                text.push(u16::from(b'?'));
            }
            text.extend(units(": unknown[]"));
            printed.push(text);
        }
        let returned: Vec<TypeId> = signatures.iter().map(|&s| self.get_return_type_of_signature(s)).collect();
        let returned = self.get_union_type(&returned);
        let mut out = units("(");
        out.extend(printed.join(&units(", ")[..]));
        out.extend(units("): "));
        out.extend(self.type_to_node_string_in(returned, context));
        out
    }

    /// A type as a signature writes it: the annotation it was declared with when that still says
    /// the type, else the type printed.
    fn written_type(&mut self, annotation: Node, t: TypeId, context: Node) -> Vec<u16> {
        if annotation.is_some() {
            let declared = self.get_type_from_type_node(annotation);
            let saved = self.auto_imports.take();
            let same = declared == t || self.type_to_string(declared) == self.type_to_string(t);
            self.auto_imports = saved;
            if same && self.collect_written(annotation, context) {
                return self.node_text(annotation);
            }
        }
        self.type_to_node_string_in(t, context)
    }

    /// What a type kept as it was written needs imported where it is written again, and
    /// whether its names still say the same there.
    fn collect_written(&mut self, node: Node, context: Node) -> bool {
        if self.auto_imports.is_none() {
            return true;
        }
        let named = match self.kind(node) {
            k::TYPE_REFERENCE => Some((self.child(node, F::TypeName), sf::TYPE)),
            k::TYPE_QUERY => Some((self.child(node, F::ExprName), sf::VALUE)),
            _ => None,
        };
        if let Some((name, meaning)) = named {
            let mut first = name;
            while self.kind(first) == k::QUALIFIED_NAME {
                first = self.child(first, F::Left);
            }
            let meaning = if first == name { meaning } else { sf::NAMESPACE };
            let symbol = self.resolve_entity_name(first, meaning, true, false, Node::NONE);
            if symbol != 0 && self.symbol(symbol).flags & sf::TYPE_PARAMETER == 0 {
                let chain = self.type_symbol_chain(symbol, context, meaning, true);
                if chain.len() > 1 {
                    // A module is not written where the name can be imported; a namespace is.
                    if self.module_specifier_of(chain[0]).is_none() {
                        return false;
                    }
                    if let Some(collected) = &mut self.auto_imports {
                        collected.push(chain[1]);
                    }
                }
            }
        }
        self.children(node).into_iter().all(|child| self.collect_written(child, context))
    }

    /// `<T>(x: number): string` for a signature.
    pub(crate) fn signature_header(&mut self, signature: SignatureId, context: Node) -> Vec<u16> {
        let declaration = self.signatures[signature as usize].declaration;
        let type_parameters = self.signatures[signature as usize].type_parameters.clone();
        let mut out = Vec::new();
        if let Some(list) = type_parameters.filter(|l| !l.is_empty()) {
            let mut generics = Vec::new();
            for &t in list.iter() {
                let symbol = self.ty(t).symbol;
                let mut text = self.symbol_name(symbol);
                if let Some(constraint) = self.get_constraint_of_type_parameter(t) {
                    text.extend(units(" extends "));
                    text.extend(self.type_to_node_string_in(constraint, context));
                }
                generics.push(text);
            }
            out.push(u16::from(b'<'));
            out.extend(generics.join(&units(", ")[..]));
            out.push(u16::from(b'>'));
        }
        let this_parameter = self.signatures[signature as usize].this_parameter;
        let parameters = self.signatures[signature as usize].parameters.clone();
        let mut printed = Vec::new();
        let this_parameter = (this_parameter != 0).then_some(this_parameter);
        for parameter in this_parameter.into_iter().chain(parameters.iter().copied()) {
            let declared = self.symbol(parameter).value_declaration;
            let declared = if declared.is_some() && self.kind(declared) == k::PARAMETER { declared } else { Node::NONE };
            let rest = declared.is_some() && self.child(declared, F::DotDotDotToken).is_some();
            let optional = declared.is_some() && (self.child(declared, F::QuestionToken).is_some() || self.child(declared, F::Initializer).is_some());
            let mut t = self.get_type_of_parameter(parameter);
            if optional {
                t = self.get_non_undefined_type(t);
            }
            let annotation = if declared.is_some() { self.child(declared, F::Type) } else { Node::NONE };
            let mut text = if rest { units("...") } else { Vec::new() };
            let name = self.symbol_name(parameter);
            text.extend(if name.is_empty() { units(MISSING_NAME) } else { name });
            if optional {
                text.push(u16::from(b'?'));
            }
            text.extend(units(": "));
            text.extend(self.written_type(annotation, t, context));
            printed.push(text);
        }
        out.push(u16::from(b'('));
        out.extend(printed.join(&units(", ")[..]));
        out.push(u16::from(b')'));
        let returned = self.get_return_type_of_signature(signature);
        // `SuppressAnyReturnType`
        if returned != self.intrinsics.any {
            let annotation = if declaration.is_some() { self.child(declaration, F::Type) } else { Node::NONE };
            out.extend(units(": "));
            out.extend(self.written_type(annotation, returned, context));
        }
        out
    }

    fn insert_members_at_start(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, class: Node, members: &[Member]) {
        let lines: Vec<&[Line]> = members.iter().map(Vec::as_slice).collect();
        self.insert_at_start(fixes, tracker, class, &lines);
    }
}
