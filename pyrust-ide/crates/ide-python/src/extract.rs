use crate::parser::ParsedDocument;
use ide_index::{RawFileExtraction, RawReexport, RawSymbol, SymbolKind};
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

const MAX_SIG_PREVIEW_CHARS: usize = 96;

#[derive(Debug, Clone)]
pub(crate) struct ImportBinding {
    pub(crate) local_name: String,
    pub(crate) module_path: String,
    pub(crate) imported_name: Option<String>,
    pub(crate) is_from: bool,
    pub(crate) relative_level: usize,
    pub(crate) line: u32,
    pub(crate) col: u32,
    pub(crate) module_span: Option<(usize, usize)>,
    pub(crate) name_span: (usize, usize),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ScopeSpan {
    pub(crate) start_byte: usize,
    pub(crate) end_byte: usize,
    /// Index into `FileExtraction::symbols` for this class or function.
    pub(crate) symbol_idx: usize,
    pub(crate) kind: SymbolKind,
}

#[derive(Debug, Clone)]
pub(crate) struct FileExtraction {
    pub(crate) symbols: Vec<RawSymbol>,
    pub(crate) imports: Vec<ImportBinding>,
    pub(crate) scopes: Vec<ScopeSpan>,
    /// Lightweight `(scope_symbol_idx, var_name) -> class_name` map for dot completion / goto-def.
    pub(crate) type_hints: HashMap<(Option<usize>, String), String>,
    /// Qualified hints `(scope_symbol_idx, var_name) -> (qualifier_expr, class_name)`, e.g. `("pd", "DataFrame")`.
    pub(crate) qualified_type_hints: HashMap<(Option<usize>, String), (String, String)>,
    /// Base class names for a class symbol index.
    pub(crate) class_bases: HashMap<usize, Vec<String>>,
}

struct Extractor<'a> {
    doc: &'a ParsedDocument,
    surface_only: bool,
    module_name: &'a str,
    is_pkg_init: bool,
    symbols: Vec<RawSymbol>,
    imports: Vec<ImportBinding>,
    reexports: Vec<RawReexport>,
    scopes: Vec<ScopeSpan>,
    type_hints: HashMap<(Option<usize>, String), String>,
    qualified_type_hints: HashMap<(Option<usize>, String), (String, String)>,
    class_bases: HashMap<usize, Vec<String>>,
    all_exports: Vec<String>,
    /// Deduplicates symbols within the same `(parent_idx, name)`.
    seen_in_scope: HashSet<(Option<usize>, String)>,
}

pub(crate) fn extract_file(doc: &ParsedDocument, module_name: &str) -> FileExtraction {
    let mut ext = Extractor {
        doc,
        surface_only: false,
        module_name,
        is_pkg_init: false,
        symbols: Vec::new(),
        imports: Vec::new(),
        reexports: Vec::new(),
        scopes: Vec::new(),
        type_hints: HashMap::new(),
        qualified_type_hints: HashMap::new(),
        class_bases: HashMap::new(),
        all_exports: Vec::new(),
        seen_in_scope: HashSet::new(),
    };

    if !module_name.is_empty() {
        let mod_doc_span = extract_docstring_span(doc.root_node());
        ext.symbols.push(RawSymbol {
            name: module_name.to_owned(),
            kind: SymbolKind::Module,
            parent_local_idx: None,
            line: 0,
            col: 0,
            name_span: (0, 0),
            sig_preview: None,
            doc_span: mod_doc_span,
        });
    }

    ext.visit_block_children(doc.root_node(), None, None, None);

    FileExtraction {
        symbols: ext.symbols,
        imports: ext.imports,
        scopes: ext.scopes,
        type_hints: ext.type_hints,
        qualified_type_hints: ext.qualified_type_hints,
        class_bases: ext.class_bases,
    }
}

/// Surface-only extraction for Cold World shards (`stdlib` and third-party packages).
/// Skips function-body locals and parameters while preserving classes, bases, methods,
/// `__init__` `self.attr` assignments, re-exports, star imports, and `__all__`.
pub(crate) fn extract_cold_file(
    doc: &ParsedDocument,
    module_name: &str,
    is_pkg_init: bool,
) -> RawFileExtraction {
    let mut ext = Extractor {
        doc,
        surface_only: true,
        module_name,
        is_pkg_init,
        symbols: Vec::new(),
        imports: Vec::new(),
        reexports: Vec::new(),
        scopes: Vec::new(),
        type_hints: HashMap::new(),
        qualified_type_hints: HashMap::new(),
        class_bases: HashMap::new(),
        all_exports: Vec::new(),
        seen_in_scope: HashSet::new(),
    };

    if !module_name.is_empty() {
        let mod_doc_span = extract_docstring_span(doc.root_node());
        ext.symbols.push(RawSymbol {
            name: module_name.to_owned(),
            kind: SymbolKind::Module,
            parent_local_idx: None,
            line: 0,
            col: 0,
            name_span: (0, 0),
            sig_preview: None,
            doc_span: mod_doc_span,
        });
    }

    ext.visit_block_children(doc.root_node(), None, None, None);

    let mut class_bases_flat = Vec::new();
    for (cls_idx, bases) in ext.class_bases {
        for base in bases {
            class_bases_flat.push((cls_idx, base));
        }
    }

    RawFileExtraction {
        symbols: ext.symbols,
        reexports: ext.reexports,
        class_bases: class_bases_flat,
        all_exports: ext.all_exports,
    }
}

impl<'a> Extractor<'a> {
    fn add_symbol(
        &mut self,
        name: &str,
        kind: SymbolKind,
        parent: Option<usize>,
        node: Node<'_>,
        sig_preview: Option<String>,
        doc_span: Option<(u32, u32)>,
        allow_duplicate: bool,
    ) -> Option<usize> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        if !allow_duplicate && !self.seen_in_scope.insert((parent, trimmed.to_owned())) {
            return None;
        }
        let (line, col) = self.doc.byte_to_line_col(node.start_byte());
        let idx = self.symbols.len();
        self.symbols.push(RawSymbol {
            name: trimmed.to_owned(),
            kind,
            parent_local_idx: parent,
            line,
            col,
            name_span: (node.start_byte() as u32, node.end_byte() as u32),
            sig_preview,
            doc_span,
        });
        Some(idx)
    }

    fn visit_block_children(
        &mut self,
        container: Node<'_>,
        parent: Option<usize>,
        enclosing_class: Option<usize>,
        self_param: Option<&str>,
    ) {
        let mut cursor = container.walk();
        for child in container.named_children(&mut cursor) {
            self.visit_node(child, parent, enclosing_class, self_param);
        }
    }

    fn visit_node(
        &mut self,
        node: Node<'_>,
        parent: Option<usize>,
        enclosing_class: Option<usize>,
        self_param: Option<&str>,
    ) {
        match node.kind() {
            "decorated_definition" => {
                if let Some(def) = node.child_by_field_name("definition") {
                    self.visit_node(def, parent, enclosing_class, self_param);
                }
            }
            "class_definition" => self.visit_class(node, parent),
            "function_definition" => self.visit_function(node, parent, enclosing_class),
            "import_statement" => self.visit_import(node, parent),
            "import_from_statement" => self.visit_import_from(node, parent),
            "expression_statement" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    match child.kind() {
                        "assignment" => {
                            self.visit_assignment(child, parent, enclosing_class, self_param)
                        }
                        "augmented_assignment" => {
                            if let Some(left) = child.child_by_field_name("left") {
                                if self.surface_only && self.doc.node_text(left).trim() == "__all__" {
                                    if let Some(right) = child.child_by_field_name("right") {
                                        self.collect_all_exports(right);
                                    }
                                    continue;
                                }
                                self.visit_target(
                                    left,
                                    parent,
                                    enclosing_class,
                                    self_param,
                                    None,
                                    None,
                                    None,
                                );
                            }
                        }
                        "named_expression" => {
                            self.visit_named_expression(child, parent, enclosing_class, self_param)
                        }
                        _ => {}
                    }
                }
            }
            "assignment" => self.visit_assignment(node, parent, enclosing_class, self_param),
            "for_statement" => {
                if self.surface_only && parent.is_some() && parent != enclosing_class {
                    return;
                }
                if let Some(left) = node.child_by_field_name("left") {
                    self.visit_target(left, parent, enclosing_class, self_param, None, None, None);
                }
                self.visit_control_bodies(node, parent, enclosing_class, self_param);
            }
            "with_statement" => {
                if self.surface_only && parent.is_some() && parent != enclosing_class {
                    return;
                }
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "with_clause" {
                        let mut wc = child.walk();
                        for item in child.named_children(&mut wc) {
                            if item.kind() == "with_item" {
                                if let Some(val) = item.child_by_field_name("value") {
                                    if val.kind() == "as_pattern" {
                                        if let Some(alias) = val.child_by_field_name("alias") {
                                            self.visit_target(
                                                alias,
                                                parent,
                                                enclosing_class,
                                                self_param,
                                                None,
                                                None,
                                                None,
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    } else if child.kind() == "block" {
                        self.visit_block_children(child, parent, enclosing_class, self_param);
                    }
                }
            }
            "except_clause" => {
                if self.surface_only && parent.is_some() && parent != enclosing_class {
                    return;
                }
                let mut saw_as = false;
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    if child.kind() == "as" {
                        saw_as = true;
                        continue;
                    }
                    if saw_as && child.kind() == "identifier" {
                        let name = self.doc.node_text(child).to_owned();
                        self.add_symbol(
                            &name,
                            SymbolKind::Variable,
                            parent,
                            child,
                            None,
                            None,
                            false,
                        );
                        saw_as = false;
                    } else if child.kind() == "block" {
                        self.visit_block_children(child, parent, enclosing_class, self_param);
                    }
                }
            }
            "if_statement" | "elif_clause" | "else_clause" | "while_statement"
            | "try_statement" | "finally_clause" | "match_statement" | "case_clause" | "block" => {
                self.visit_control_bodies(node, parent, enclosing_class, self_param);
            }
            _ => {}
        }
    }

    fn visit_control_bodies(
        &mut self,
        node: Node<'_>,
        parent: Option<usize>,
        enclosing_class: Option<usize>,
        self_param: Option<&str>,
    ) {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            match child.kind() {
                "block" | "elif_clause" | "else_clause" | "except_clause" | "finally_clause"
                | "case_clause" => {
                    self.visit_node(child, parent, enclosing_class, self_param);
                }
                _ => {
                    if node.kind() == "block" {
                        self.visit_node(child, parent, enclosing_class, self_param);
                    }
                }
            }
        }
    }

    fn visit_class(&mut self, node: Node<'_>, parent: Option<usize>) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.doc.node_text(name_node).to_owned();
        let supers = node.child_by_field_name("superclasses");
        let sig_preview = supers.map(|s| compact_sig(self.doc.node_text(s)));
        let body = node.child_by_field_name("body");
        let doc_span = body.and_then(extract_docstring_span);

        let class_idx = self.add_symbol(
            &name,
            SymbolKind::Class,
            parent,
            name_node,
            sig_preview,
            doc_span,
            true,
        );

        if let Some(cidx) = class_idx {
            if let Some(super_node) = supers {
                let bases = extract_base_class_names(self.doc, super_node);
                if !bases.is_empty() {
                    self.class_bases.insert(cidx, bases);
                }
            }
            if let Some(body_node) = body {
                self.scopes.push(ScopeSpan {
                    start_byte: body_node.start_byte(),
                    end_byte: node.end_byte(),
                    symbol_idx: cidx,
                    kind: SymbolKind::Class,
                });
                self.visit_block_children(body_node, Some(cidx), Some(cidx), None);
            }
        }
    }

    fn visit_function(
        &mut self,
        node: Node<'_>,
        parent: Option<usize>,
        enclosing_class: Option<usize>,
    ) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.doc.node_text(name_node).to_owned();
        let is_method = parent.is_some() && parent == enclosing_class;
        let kind = if is_method {
            SymbolKind::Method
        } else {
            SymbolKind::Function
        };

        let params_node = node.child_by_field_name("parameters");
        let ret_node = node.child_by_field_name("return_type");
        let sig_preview = match (params_node, ret_node) {
            (Some(p), Some(r)) => Some(compact_sig(&format!(
                "{} -> {}",
                self.doc.node_text(p),
                self.doc.node_text(r)
            ))),
            (Some(p), None) => Some(compact_sig(self.doc.node_text(p))),
            _ => None,
        };

        let body = node.child_by_field_name("body");
        let doc_span = body.and_then(extract_docstring_span);

        let fn_idx = self.add_symbol(&name, kind, parent, name_node, sig_preview, doc_span, true);
        let Some(fidx) = fn_idx else {
            return;
        };

        let mut self_param: Option<String> = None;
        if let Some(params) = params_node {
            let mut cursor = params.walk();
            for (param_pos, param) in params.named_children(&mut cursor).enumerate() {
                if let Some((pname_node, ptype)) = extract_parameter(self.doc, param) {
                    let pname = self.doc.node_text(pname_node).to_owned();
                    if is_method && param_pos == 0 && (pname == "self" || pname == "cls") {
                        self_param = Some(pname.clone());
                    }
                    if self.surface_only {
                        continue;
                    }
                    let preview = ptype.as_ref().map(|t| format!(": {}", compact_sig(t)));
                    if let Some(t) = ptype {
                        if let Some((qual, simple)) = split_qualified_type_name(&t) {
                            self.qualified_type_hints
                                .insert((Some(fidx), pname.clone()), (qual, simple.clone()));
                            self.type_hints.insert((Some(fidx), pname.clone()), simple);
                        } else if let Some(simple) = simple_type_name(&t) {
                            self.type_hints.insert((Some(fidx), pname.clone()), simple);
                        }
                    }
                    self.add_symbol(
                        &pname,
                        SymbolKind::Parameter,
                        Some(fidx),
                        pname_node,
                        preview,
                        None,
                        false,
                    );
                }
            }
        }

        if let Some(body_node) = body {
            if self.surface_only {
                // Only inspect `__init__` in cold packages to pick up `self.attr` fields.
                if is_method && name == "__init__" {
                    if let Some(sp) = self_param.as_deref() {
                        self.visit_self_attrs_only(body_node, enclosing_class, sp);
                    }
                }
                return;
            }
            self.scopes.push(ScopeSpan {
                start_byte: body_node.start_byte(),
                end_byte: node.end_byte(),
                symbol_idx: fidx,
                kind,
            });
            self.visit_block_children(
                body_node,
                Some(fidx),
                enclosing_class,
                self_param.as_deref(),
            );
        }
    }

    fn visit_self_attrs_only(
        &mut self,
        node: Node<'_>,
        enclosing_class: Option<usize>,
        self_param: &str,
    ) {
        let Some(cidx) = enclosing_class else {
            return;
        };
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            match child.kind() {
                "function_definition" | "class_definition" => continue,
                "assignment" => {
                    if let Some(left) = child.child_by_field_name("left") {
                        if left.kind() == "attribute" {
                            let ann = child
                                .child_by_field_name("type")
                                .map(|t| self.doc.node_text(t).to_owned());
                            self.visit_target(
                                left,
                                Some(cidx),
                                Some(cidx),
                                Some(self_param),
                                ann.as_deref(),
                                None,
                                None,
                            );
                        }
                    }
                }
                _ => self.visit_self_attrs_only(child, enclosing_class, self_param),
            }
        }
    }

    fn collect_all_exports(&mut self, rhs: Node<'_>) {
        let mut cursor = rhs.walk();
        for child in rhs.named_children(&mut cursor) {
            if child.kind() == "string" {
                let raw = self.doc.node_text(child).trim();
                let unquoted = raw
                    .trim_start_matches(['r', 'u', 'R', 'U'])
                    .trim_matches(['"', '\'']);
                if !unquoted.is_empty() && !self.all_exports.iter().any(|e| e == unquoted) {
                    self.all_exports.push(unquoted.to_owned());
                }
            }
        }
    }

    fn visit_assignment(
        &mut self,
        node: Node<'_>,
        parent: Option<usize>,
        enclosing_class: Option<usize>,
        self_param: Option<&str>,
    ) {
        let ann = node
            .child_by_field_name("type")
            .map(|t| self.doc.node_text(t).to_owned());
        let rhs_node = node.child_by_field_name("right");
        if self.surface_only && parent.is_none() {
            if let (Some(left), Some(right)) = (node.child_by_field_name("left"), rhs_node) {
                if left.kind() == "identifier" && self.doc.node_text(left).trim() == "__all__" {
                    self.collect_all_exports(right);
                }
            }
        }
        let rhs_ctor = rhs_node.and_then(|r| infer_rhs_class_name(self.doc, r));
        let rhs_qual = rhs_node.and_then(|r| infer_rhs_qualified_class(self.doc, r));
        if let Some(left) = node.child_by_field_name("left") {
            self.visit_target(
                left,
                parent,
                enclosing_class,
                self_param,
                ann.as_deref(),
                rhs_ctor.as_deref(),
                rhs_qual,
            );
        }
    }

    fn visit_named_expression(
        &mut self,
        node: Node<'_>,
        parent: Option<usize>,
        enclosing_class: Option<usize>,
        self_param: Option<&str>,
    ) {
        let rhs_node = node.child_by_field_name("value");
        let rhs_ctor = rhs_node.and_then(|r| infer_rhs_class_name(self.doc, r));
        let rhs_qual = rhs_node.and_then(|r| infer_rhs_qualified_class(self.doc, r));
        if let Some(name_node) = node.child_by_field_name("name") {
            self.visit_target(
                name_node,
                parent,
                enclosing_class,
                self_param,
                None,
                rhs_ctor.as_deref(),
                rhs_qual,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn visit_target(
        &mut self,
        target: Node<'_>,
        parent: Option<usize>,
        enclosing_class: Option<usize>,
        self_param: Option<&str>,
        annotation: Option<&str>,
        rhs_class: Option<&str>,
        rhs_qual: Option<(String, String)>,
    ) {
        match target.kind() {
            "identifier" => {
                if self.surface_only && parent.is_some() && parent != enclosing_class {
                    return;
                }
                let name = self.doc.node_text(target).to_owned();
                let sig_preview = annotation.map(|t| format!(": {}", compact_sig(t)));
                self.add_symbol(
                    &name,
                    SymbolKind::Variable,
                    parent,
                    target,
                    sig_preview,
                    None,
                    false,
                );
                if !self.surface_only {
                    let qual = annotation
                        .and_then(split_qualified_type_name)
                        .or(rhs_qual);
                    if let Some((q, cls)) = qual {
                        self.qualified_type_hints
                            .entry((parent, name.clone()))
                            .or_insert((q, cls.clone()));
                        self.type_hints.entry((parent, name)).or_insert(cls);
                    } else {
                        let hinted = annotation
                            .and_then(simple_type_name)
                            .or_else(|| rhs_class.map(str::to_owned));
                        if let Some(cls) = hinted {
                            self.type_hints.entry((parent, name)).or_insert(cls);
                        }
                    }
                }
            }
            "attribute" => {
                // Capture `self.attr = ...` as a class attribute on the enclosing class.
                if let (Some(cidx), Some(self_name)) = (enclosing_class, self_param) {
                    if let (Some(obj), Some(attr)) = (
                        target.child_by_field_name("object"),
                        target.child_by_field_name("attribute"),
                    ) {
                        if obj.kind() == "identifier"
                            && self.doc.node_text(obj) == self_name
                            && attr.kind() == "identifier"
                        {
                            let attr_name = self.doc.node_text(attr).to_owned();
                            let sig_preview = annotation.map(|t| format!(": {}", compact_sig(t)));
                            self.add_symbol(
                                &attr_name,
                                SymbolKind::Variable,
                                Some(cidx),
                                attr,
                                sig_preview,
                                None,
                                false,
                            );
                            if !self.surface_only {
                                let qual = annotation
                                    .and_then(split_qualified_type_name)
                                    .or(rhs_qual);
                                if let Some((q, cls)) = qual {
                                    self.qualified_type_hints
                                        .entry((Some(cidx), attr_name.clone()))
                                        .or_insert((q, cls.clone()));
                                    self.type_hints
                                        .entry((Some(cidx), attr_name))
                                        .or_insert(cls);
                                } else {
                                    let hinted = annotation
                                        .and_then(simple_type_name)
                                        .or_else(|| rhs_class.map(str::to_owned));
                                    if let Some(cls) = hinted {
                                        self.type_hints
                                            .entry((Some(cidx), attr_name))
                                            .or_insert(cls);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            "pattern_list" | "tuple_pattern" | "list_pattern" | "expression_list" => {
                let mut cursor = target.walk();
                for child in target.named_children(&mut cursor) {
                    self.visit_target(child, parent, enclosing_class, self_param, None, None, None);
                }
            }
            _ => {}
        }
    }

    fn visit_import(&mut self, node: Node<'_>, parent: Option<usize>) {
        if self.surface_only && parent.is_some() {
            return;
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            match child.kind() {
                "dotted_name" => {
                    let mod_path = self.doc.node_text(child).trim().to_owned();
                    let local_name = mod_path.split('.').next().unwrap_or(&mod_path).to_owned();
                    if self.surface_only {
                        self.reexports.push(RawReexport {
                            exported_name: local_name,
                            target_module: mod_path,
                            target_name: None,
                            is_from: false,
                        });
                        continue;
                    }
                    let (line, col) = self.doc.byte_to_line_col(child.start_byte());
                    let sig = Some(format!("import {mod_path}"));
                    self.add_symbol(
                        &local_name,
                        SymbolKind::ImportAlias,
                        parent,
                        child,
                        sig,
                        None,
                        false,
                    );
                    self.imports.push(ImportBinding {
                        local_name,
                        module_path: mod_path,
                        imported_name: None,
                        is_from: false,
                        relative_level: 0,
                        line,
                        col,
                        module_span: Some((child.start_byte(), child.end_byte())),
                        name_span: (child.start_byte(), child.end_byte()),
                    });
                }
                "aliased_import" => {
                    let Some(name_node) = child.child_by_field_name("name") else {
                        continue;
                    };
                    let mod_path = self.doc.node_text(name_node).trim().to_owned();
                    let alias_node = child.child_by_field_name("alias").unwrap_or(name_node);
                    let local_name = self.doc.node_text(alias_node).trim().to_owned();
                    if self.surface_only {
                        self.reexports.push(RawReexport {
                            exported_name: local_name,
                            target_module: mod_path,
                            target_name: None,
                            is_from: false,
                        });
                        continue;
                    }
                    let (line, col) = self.doc.byte_to_line_col(alias_node.start_byte());
                    let sig = Some(format!("import {mod_path}"));
                    self.add_symbol(
                        &local_name,
                        SymbolKind::ImportAlias,
                        parent,
                        alias_node,
                        sig,
                        None,
                        false,
                    );
                    self.imports.push(ImportBinding {
                        local_name,
                        module_path: mod_path,
                        imported_name: None,
                        is_from: false,
                        relative_level: 0,
                        line,
                        col,
                        module_span: Some((name_node.start_byte(), name_node.end_byte())),
                        name_span: (alias_node.start_byte(), alias_node.end_byte()),
                    });
                }
                _ => {}
            }
        }
    }

    fn visit_import_from(&mut self, node: Node<'_>, parent: Option<usize>) {
        if self.surface_only && parent.is_some() {
            return;
        }
        let mut relative_level = 0usize;
        let mut module_path = String::new();
        let mut module_span = None;

        if let Some(mod_node) = node.child_by_field_name("module_name") {
            module_span = Some((mod_node.start_byte(), mod_node.end_byte()));
            if mod_node.kind() == "relative_import" {
                let mut mc = mod_node.walk();
                for sub in mod_node.named_children(&mut mc) {
                    if sub.kind() == "import_prefix" {
                        relative_level = self
                            .doc
                            .node_text(sub)
                            .chars()
                            .filter(|&c| c == '.')
                            .count();
                    } else if sub.kind() == "dotted_name" {
                        module_path = self.doc.node_text(sub).trim().to_owned();
                    }
                }
            } else {
                module_path = self.doc.node_text(mod_node).trim().to_owned();
            }
        }

        let resolved_target_mod = if self.surface_only {
            resolve_relative_module(
                self.module_name,
                self.is_pkg_init,
                relative_level,
                &module_path,
            )
        } else {
            module_path.clone()
        };

        // Handle `from pkg._api import *` re-exports in cold shards.
        if self.surface_only {
            let mut wc = node.walk();
            let has_star = node
                .named_children(&mut wc)
                .any(|c| c.kind() == "wildcard_import");
            if has_star {
                if !resolved_target_mod.is_empty() {
                    self.reexports.push(RawReexport {
                        exported_name: "*".to_owned(),
                        target_module: resolved_target_mod,
                        target_name: None,
                        is_from: true,
                    });
                }
                return;
            }
        }

        let mut cursor = node.walk();
        for item in node.children_by_field_name("name", &mut cursor) {
            match item.kind() {
                "dotted_name" | "identifier" => {
                    let imported = self.doc.node_text(item).trim().to_owned();
                    let local_name = imported.clone();
                    if self.surface_only {
                        if !resolved_target_mod.is_empty() {
                            self.reexports.push(RawReexport {
                                exported_name: local_name,
                                target_module: resolved_target_mod.clone(),
                                target_name: Some(imported),
                                is_from: true,
                            });
                        }
                        continue;
                    }
                    let (line, col) = self.doc.byte_to_line_col(item.start_byte());
                    let dots = ".".repeat(relative_level);
                    let sig = Some(format!("from {dots}{module_path} import {imported}"));
                    self.add_symbol(
                        &local_name,
                        SymbolKind::ImportAlias,
                        parent,
                        item,
                        sig,
                        None,
                        false,
                    );
                    self.imports.push(ImportBinding {
                        local_name,
                        module_path: module_path.clone(),
                        imported_name: Some(imported),
                        is_from: true,
                        relative_level,
                        line,
                        col,
                        module_span,
                        name_span: (item.start_byte(), item.end_byte()),
                    });
                }
                "aliased_import" => {
                    let Some(name_node) = item.child_by_field_name("name") else {
                        continue;
                    };
                    let imported = self.doc.node_text(name_node).trim().to_owned();
                    let alias_node = item.child_by_field_name("alias").unwrap_or(name_node);
                    let local_name = self.doc.node_text(alias_node).trim().to_owned();
                    if self.surface_only {
                        if !resolved_target_mod.is_empty() {
                            self.reexports.push(RawReexport {
                                exported_name: local_name,
                                target_module: resolved_target_mod.clone(),
                                target_name: Some(imported),
                                is_from: true,
                            });
                        }
                        continue;
                    }
                    let (line, col) = self.doc.byte_to_line_col(alias_node.start_byte());
                    let dots = ".".repeat(relative_level);
                    let sig = Some(format!("from {dots}{module_path} import {imported}"));
                    self.add_symbol(
                        &local_name,
                        SymbolKind::ImportAlias,
                        parent,
                        alias_node,
                        sig,
                        None,
                        false,
                    );
                    self.imports.push(ImportBinding {
                        local_name,
                        module_path: module_path.clone(),
                        imported_name: Some(imported),
                        is_from: true,
                        relative_level,
                        line,
                        col,
                        module_span,
                        name_span: (name_node.start_byte(), name_node.end_byte()),
                    });
                }
                _ => {}
            }
        }
    }
}

fn resolve_relative_module(
    current_module: &str,
    is_pkg_init: bool,
    level: usize,
    rel_mod: &str,
) -> String {
    if level == 0 {
        return rel_mod.to_owned();
    }
    let mut parts: Vec<&str> = if current_module.is_empty() {
        Vec::new()
    } else {
        current_module.split('.').collect()
    };
    let drop_count = if is_pkg_init {
        level.saturating_sub(1)
    } else {
        level
    };
    let keep = parts.len().saturating_sub(drop_count);
    parts.truncate(keep);
    if !rel_mod.is_empty() {
        for seg in rel_mod.split('.') {
            if !seg.is_empty() {
                parts.push(seg);
            }
        }
    }
    parts.join(".")
}

fn extract_docstring_span(block: Node<'_>) -> Option<(u32, u32)> {
    let first = block.named_child(0)?;
    if first.kind() != "expression_statement" {
        return None;
    }
    let expr = first.named_child(0)?;
    if expr.kind() == "string" {
        Some((expr.start_byte() as u32, expr.end_byte() as u32))
    } else {
        None
    }
}

fn extract_parameter<'a>(
    doc: &ParsedDocument,
    param: Node<'a>,
) -> Option<(Node<'a>, Option<String>)> {
    match param.kind() {
        "identifier" => Some((param, None)),
        "default_parameter" => param.child_by_field_name("name").map(|n| (n, None)),
        "typed_parameter" => {
            let ty = param
                .child_by_field_name("type")
                .map(|t| doc.node_text(t).to_owned());
            let mut cursor = param.walk();
            let name_node = param.named_children(&mut cursor).find(|c| {
                c.kind() == "identifier"
                    || c.kind() == "list_splat_pattern"
                    || c.kind() == "dictionary_splat_pattern"
            })?;
            let id_node = if name_node.kind() == "identifier" {
                name_node
            } else {
                name_node.named_child(0)?
            };
            Some((id_node, ty))
        }
        "typed_default_parameter" => {
            let ty = param
                .child_by_field_name("type")
                .map(|t| doc.node_text(t).to_owned());
            param.child_by_field_name("name").map(|n| (n, ty))
        }
        "list_splat_pattern" | "dictionary_splat_pattern" => {
            param.named_child(0).map(|n| (n, None))
        }
        _ => None,
    }
}

fn extract_base_class_names(doc: &ParsedDocument, arg_list: Node<'_>) -> Vec<String> {
    let mut bases = Vec::new();
    let mut cursor = arg_list.walk();
    for child in arg_list.named_children(&mut cursor) {
        if let Some(name) = simple_type_name(doc.node_text(child)) {
            bases.push(name);
        }
    }
    bases
}

fn infer_rhs_class_name(doc: &ParsedDocument, rhs: Node<'_>) -> Option<String> {
    if rhs.kind() != "call" {
        return None;
    }
    let func = rhs.child_by_field_name("function")?;
    let name = match func.kind() {
        "identifier" => doc.node_text(func).trim(),
        "attribute" => func
            .child_by_field_name("attribute")
            .map(|a| doc.node_text(a).trim())?,
        _ => return None,
    };
    if name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
        Some(name.to_owned())
    } else {
        None
    }
}

fn infer_rhs_qualified_class(doc: &ParsedDocument, rhs: Node<'_>) -> Option<(String, String)> {
    if rhs.kind() != "call" {
        return None;
    }
    let func = rhs.child_by_field_name("function")?;
    if func.kind() != "attribute" {
        return None;
    }
    let obj = func.child_by_field_name("object")?;
    let attr = func.child_by_field_name("attribute")?;
    let qual = doc.node_text(obj).trim();
    let name = doc.node_text(attr).trim();
    if !qual.is_empty() && name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
        Some((qual.to_owned(), name.to_owned()))
    } else {
        None
    }
}

fn split_qualified_type_name(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    let base = trimmed.split('[').next()?.trim();
    let (qual, tail) = base.rsplit_once('.')?;
    let qual = qual.trim();
    let tail = tail.trim();
    if !qual.is_empty()
        && !tail.is_empty()
        && qual
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        && tail.chars().all(|c| c.is_alphanumeric() || c == '_')
    {
        Some((qual.to_owned(), tail.to_owned()))
    } else {
        None
    }
}

fn simple_type_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let base = trimmed.split('[').next()?.trim();
    let tail = base.rsplit('.').next()?.trim();
    if !tail.is_empty() && tail.chars().all(|c| c.is_alphanumeric() || c == '_') {
        Some(tail.to_owned())
    } else {
        None
    }
}

fn compact_sig(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_ws = false;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
        if out.chars().count() >= MAX_SIG_PREVIEW_CHARS {
            out.push_str("...");
            break;
        }
    }
    out.trim().to_owned()
}

/// Finds the enclosing scope symbol indices (innermost first) for `byte_offset`.
pub(crate) fn enclosing_scopes(extraction: &FileExtraction, byte_offset: usize) -> Vec<usize> {
    let mut matches: Vec<&ScopeSpan> = extraction
        .scopes
        .iter()
        .filter(|s| byte_offset >= s.start_byte && byte_offset <= s.end_byte)
        .collect();
    matches.sort_by_key(|s| s.end_byte.saturating_sub(s.start_byte));
    matches.into_iter().map(|s| s.symbol_idx).collect()
}

/// Finds the innermost enclosing class symbol index (if any) for `byte_offset`.
pub(crate) fn enclosing_class(extraction: &FileExtraction, byte_offset: usize) -> Option<usize> {
    let mut matches: Vec<&ScopeSpan> = extraction
        .scopes
        .iter()
        .filter(|s| {
            s.kind == SymbolKind::Class && byte_offset >= s.start_byte && byte_offset <= s.end_byte
        })
        .collect();
    matches.sort_by_key(|s| s.end_byte.saturating_sub(s.start_byte));
    matches.first().map(|s| s.symbol_idx)
}
