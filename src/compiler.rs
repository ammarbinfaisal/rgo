use crate::ir::{Function, Instr, Literal, Program};
use std::collections::{BTreeMap, HashMap};
use tree_sitter::{Node, Parser};

#[cfg(test)]
#[path = "compiler/tests.rs"]
mod tests;

const BASIC_TYPES: &[&str] = &[
    "bool", "byte", "error", "float32", "float64", "int", "int8", "int16", "int32",
    "int64", "rune", "string", "uint", "uint8", "uint16", "uint32", "uint64", "uintptr",
];

fn is_integer_basic(name: &str) -> bool {
    matches!(
        name,
        "byte"
            | "int"
            | "int8"
            | "int16"
            | "int32"
            | "int64"
            | "rune"
            | "uint"
            | "uint8"
            | "uint16"
            | "uint32"
            | "uint64"
            | "uintptr"
    )
}

fn is_float_basic(name: &str) -> bool {
    matches!(name, "float32" | "float64")
}

fn is_basic_type(name: &str) -> bool {
    BASIC_TYPES.contains(&name)
}

#[derive(Clone, Debug, PartialEq)]
enum Ty {
    Basic(String),
    Slice(Box<Ty>),
    Array(usize, Box<Ty>),
    Pointer(Box<Ty>),
    Func(Box<FuncSig>),
    Nil,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
struct FuncSig {
    params: Vec<Ty>,
    results: Vec<Ty>,
}

impl Ty {
    fn is_numeric(&self) -> bool {
        match self {
            Ty::Basic(name) => is_integer_basic(name) || is_float_basic(name),
            _ => false,
        }
    }

    fn is_integer(&self) -> bool {
        matches!(self, Ty::Basic(name) if is_integer_basic(name))
    }

    fn is_float(&self) -> bool {
        matches!(self, Ty::Basic(name) if is_float_basic(name))
    }

    fn is_string(&self) -> bool {
        matches!(self, Ty::Basic(name) if name == "string")
    }

    fn is_bool(&self) -> bool {
        matches!(self, Ty::Basic(name) if name == "bool")
    }

    fn source(&self) -> String {
        match self {
            Ty::Basic(name) => name.clone(),
            Ty::Slice(elem) => format!("[]{}", elem.source()),
            Ty::Array(len, elem) => format!("[{}]{}", len, elem.source()),
            Ty::Pointer(elem) => format!("*{}", elem.source()),
            Ty::Func(sig) => {
                let params = sig
                    .params
                    .iter()
                    .map(Ty::source)
                    .collect::<Vec<_>>()
                    .join(", ");
                if sig.results.is_empty() {
                    format!("func({})", params)
                } else if sig.results.len() == 1 {
                    format!("func({}) {}", params, sig.results[0].source())
                } else {
                    let results = sig
                        .results
                        .iter()
                        .map(Ty::source)
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("func({}) ({})", params, results)
                }
            }
            Ty::Nil => "nil".to_string(),
            Ty::Unknown => "interface{}".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum CVal {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Nil,
}

impl CVal {
    fn literal(&self) -> Literal {
        match self {
            CVal::Int(v) => Literal::Int(*v),
            CVal::Float(v) => Literal::Float(*v),
            CVal::Bool(v) => Literal::Bool(*v),
            CVal::Str(v) => Literal::Str(v.clone()),
            CVal::Nil => Literal::Nil,
        }
    }

    fn ty(&self) -> Ty {
        match self {
            CVal::Int(_) => Ty::Basic("int".to_string()),
            CVal::Float(_) => Ty::Basic("float64".to_string()),
            CVal::Bool(_) => Ty::Basic("bool".to_string()),
            CVal::Str(_) => Ty::Basic("string".to_string()),
            CVal::Nil => Ty::Nil,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum SymKind {
    Var,
    Const,
    Func,
    Type,
}

#[derive(Clone, Debug)]
struct Symbol {
    runtime_name: String,
    ty: Ty,
    kind: SymKind,
    cval: Option<CVal>,
}

#[derive(Clone, Debug, Default)]
struct Scope {
    vars: HashMap<String, Symbol>,
}

#[derive(Clone, Debug)]
struct ExprVal {
    ty: Ty,
    count: usize,
    result_types: Vec<Ty>,
}

impl ExprVal {
    fn single(ty: Ty) -> Self {
        ExprVal {
            ty,
            count: 1,
            result_types: Vec::new(),
        }
    }

    fn void() -> Self {
        ExprVal {
            ty: Ty::Unknown,
            count: 0,
            result_types: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
struct LoopCtx {
    id: usize,
    label: Option<String>,
    break_label: usize,
    break_depth: usize,
    continue_label: usize,
    continue_depth: usize,
}

#[derive(Clone, Debug)]
struct SwitchCtx {
    id: usize,
    label: Option<String>,
    break_label: usize,
    break_depth: usize,
}

#[derive(Clone, Debug)]
enum Ctl {
    Loop(LoopCtx),
    Switch(SwitchCtx),
}

struct Compiler<'s> {
    src: &'s str,
    globals: HashMap<String, Symbol>,
    type_decls: HashMap<String, Ty>,
    functions_out: BTreeMap<String, Function>,
    scopes: Vec<Scope>,
    scope_depth: usize,
    code: Vec<Instr>,
    control: Vec<Ctl>,
    fn_results: Vec<(String, Ty)>,
    current_func_name: String,
    temp_id: usize,
    loop_id: usize,
    ctrl_id: usize,
    pending_jumps: Vec<PendingJump>,
}

struct PendingJump {
    code_idx: usize,
    target_id: usize,
    is_continue: bool,
}

#[derive(Clone)]
struct ParsedParam {
    name: Option<String>,
    ty: Ty,
    line: usize,
}

struct ParsedSig {
    params: Vec<ParsedParam>,
    results: Vec<(String, Ty, usize)>,
}

pub fn compile(source: &str) -> Result<Program, String> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_go::LANGUAGE.into())
        .map_err(|_| "line 1: syntax error: failed to load Go grammar".to_string())?;
    let tree = parser
        .parse(source, None)
        .ok_or_else(|| "line 1: syntax error: parser failed".to_string())?;
    let root = tree.root_node();
    if root.has_error() {
        let (line, detail) = find_syntax_error(root).unwrap_or((1, "unexpected token".to_string()));
        return Err(format!("line {}: syntax error: {}", line, detail));
    }
    let mut has_package = false;
    for child in named_children(root) {
        if child.kind() == "package_clause" {
            has_package = true;
        }
    }
    if !has_package {
        return Err("line 1: syntax error: expected package declaration".to_string());
    }

    let mut compiler = Compiler {
        src: source,
        globals: HashMap::new(),
        type_decls: HashMap::new(),
        functions_out: BTreeMap::new(),
        scopes: Vec::new(),
        scope_depth: 0,
        code: Vec::new(),
        control: Vec::new(),
        fn_results: Vec::new(),
        current_func_name: String::new(),
        temp_id: 0,
        loop_id: 0,
        ctrl_id: 0,
        pending_jumps: Vec::new(),
    };

    compiler.check_top_level_names(root)?;
    compiler.collect_type_decls(root)?;

    // Package-level constants are evaluated first so function signatures and
    // variable initializers can use them.
    for child in named_children(root) {
        match child.kind() {
            "const_declaration" => compiler.compile_const_decl(child, true)?,
            "type_declaration" | "package_clause" | "import_declaration" => {}
            "var_declaration" | "function_declaration" => {}
            "method_declaration" => {
                return Err(compiler.err_node(child, "unsupported method declaration"));
            }
            _ => {}
        }
    }

    // Register all function signatures before compiling any bodies.
    for child in named_children(root) {
        if child.kind() == "function_declaration" {
            compiler.register_function_decl(child)?;
        }
    }

    // Package-level variables, in source order.
    for child in named_children(root) {
        match child.kind() {
            "var_declaration" => compiler.compile_var_decl(child, true)?,
            "method_declaration" => {
                return Err(compiler.err_node(child, "unsupported method declaration"));
            }
            _ => {}
        }
    }
    let mut init = std::mem::take(&mut compiler.code);

    // Compile function bodies.
    let mut init_names: Vec<String> = Vec::new();
    for child in named_children(root) {
        if child.kind() == "function_declaration" {
            let name = compiler
                .text(child.child_by_field_name("name").unwrap_or(child))
                .to_string();
            if name == "init" {
                let key = if init_names.is_empty() {
                    "init".to_string()
                } else {
                    format!("init#{}", init_names.len())
                };
                let func = compiler.compile_function_decl(child, &key)?;
                compiler.functions_out.insert(key.clone(), func);
                init_names.push(key);
            } else {
                let func = compiler.compile_function_decl(child, &name)?;
                compiler.functions_out.insert(name, func);
            }
        }
    }
    for name in init_names {
        init.push(Instr::Load(name));
        init.push(Instr::Call(0));
        init.push(Instr::Drop);
    }

    crate::types::check(root, source)?;
    let functions = std::mem::take(&mut compiler.functions_out);
    Ok(Program { functions, init })
}

fn named_children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|n| n.kind() != "comment")
        .collect()
}

fn all_children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.children(&mut cursor).collect()
}

fn field_children<'t>(node: Node<'t>, field: &str) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.children_by_field_name(field, &mut cursor)
        .filter(|n| n.is_named() && n.kind() != "comment")
        .collect()
}

fn find_syntax_error(node: Node) -> Option<(usize, String)> {
    if node.is_missing() {
        return Some((node.start_position().row + 1, format!("missing {}", node.kind())));
    }
    if node.is_error() {
        return Some((node.start_position().row + 1, "unexpected token".to_string()));
    }
    if !node.has_error() {
        return None;
    }
    for i in 0..node.child_count() {
        if let Some(child) = node.child(i) {
            if child.has_error() || child.is_error() || child.is_missing() {
                if let Some(found) = find_syntax_error(child) {
                    return Some(found);
                }
            }
        }
    }
    Some((node.start_position().row + 1, "unexpected token".to_string()))
}

impl<'s> Compiler<'s> {
    fn text(&self, node: Node) -> &'s str {
        let src: &'s str = self.src;
        node.utf8_text(src.as_bytes()).unwrap_or("")
    }

    fn line(&self, node: Node) -> usize {
        node.start_position().row + 1
    }

    fn err_node(&self, node: Node, msg: impl AsRef<str>) -> String {
        format!("line {}: {}", self.line(node), msg.as_ref())
    }

    fn err_line(&self, line: usize, msg: impl AsRef<str>) -> String {
        format!("line {}: {}", line, msg.as_ref())
    }

    fn emit(&mut self, instr: Instr) -> usize {
        let idx = self.code.len();
        self.code.push(instr);
        idx
    }

    fn emit_jump_placeholder(&mut self) -> usize {
        self.emit(Instr::Jump(usize::MAX))
    }

    fn emit_jump_false_placeholder(&mut self) -> usize {
        self.emit(Instr::JumpFalse(usize::MAX))
    }

    fn patch_jump(&mut self, idx: usize, target: usize) {
        match &mut self.code[idx] {
            Instr::Jump(t) | Instr::JumpFalse(t) => *t = target,
            _ => {}
        }
    }

    fn patch_here(&mut self, idx: usize) {
        let target = self.code.len();
        self.patch_jump(idx, target);
    }

    fn fresh_temp(&mut self, prefix: &str) -> String {
        let id = self.temp_id;
        self.temp_id += 1;
        format!("${}{}", prefix, id)
    }

    fn fresh_loop_id(&mut self) -> usize {
        let id = self.loop_id;
        self.loop_id += 1;
        id
    }

    fn lookup(&self, name: &str) -> Option<Symbol> {
        for scope in self.scopes.iter().rev() {
            if let Some(sym) = scope.vars.get(name) {
                return Some(sym.clone());
            }
        }
        self.globals.get(name).cloned()
    }

    fn push_scope(&mut self) {
        self.scopes.push(Scope::default());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn enter_scope(&mut self) {
        self.push_scope();
        self.emit(Instr::Enter);
        self.scope_depth += 1;
    }

    fn leave_scope(&mut self) {
        self.emit(Instr::Leave);
        self.scope_depth -= 1;
        self.pop_scope();
    }

    fn emit_leaves(&mut self, count: usize) {
        for _ in 0..count {
            self.emit(Instr::Leave);
        }
    }

    fn current_scope(&mut self) -> &mut Scope {
        self.scopes.last_mut().expect("a current scope must exist")
    }

    fn declare_symbol(&mut self, name: &str, sym: Symbol, line: usize) -> Result<(), String> {
        if name == "_" {
            return Ok(());
        }
        let exists = self.scopes.last().is_some_and(|s| s.vars.contains_key(name));
        if exists {
            return Err(self.err_line(line, format!("{} redeclared in this block", name)));
        }
        if self.scopes.is_empty() {
            if self.globals.contains_key(name) {
                return Err(self.err_line(line, format!("{} redeclared in this block", name)));
            }
            self.globals.insert(name.to_string(), sym);
        } else {
            self.current_scope().vars.insert(name.to_string(), sym);
        }
        Ok(())
    }

    fn declare_global_symbol(&mut self, name: &str, sym: Symbol, line: usize) -> Result<(), String> {
        if name == "_" {
            return Ok(());
        }
        if self.globals.contains_key(name) {
            return Err(self.err_line(line, format!("{} redeclared in this block", name)));
        }
        self.globals.insert(name.to_string(), sym);
        Ok(())
    }

    fn check_top_level_names(&self, root: Node) -> Result<(), String> {
        let mut names: HashMap<String, ()> = HashMap::new();
        for child in named_children(root) {
            match child.kind() {
                "function_declaration" => {
                    let name_node = match child.child_by_field_name("name") {
                        Some(n) => n,
                        None => return Err(self.err_node(child, "missing function name")),
                    };
                    let name = self.text(name_node);
                    if name == "init" {
                        continue;
                    }
                    if names.contains_key(name) {
                        return Err(self.err_node(
                            name_node,
                            format!("{} redeclared in this block", name),
                        ));
                    }
                    names.insert(name.to_string(), ());
                }
                "var_declaration" | "const_declaration" => {
                    for spec in self.decl_specs(child) {
                        for name_node in field_children(spec, "name") {
                            let name = self.text(name_node);
                            if name == "_" {
                                continue;
                            }
                            if names.contains_key(name) {
                                return Err(self.err_node(
                                    name_node,
                                    format!("{} redeclared in this block", name),
                                ));
                            }
                            names.insert(name.to_string(), ());
                        }
                    }
                }
                "type_declaration" => {
                    for spec in self.type_spec_nodes(child) {
                        if let Some(name_node) = spec.child_by_field_name("name") {
                            let name = self.text(name_node);
                            if names.contains_key(name) {
                                return Err(self.err_node(
                                    name_node,
                                    format!("{} redeclared in this block", name),
                                ));
                            }
                            names.insert(name.to_string(), ());
                        }
                    }
                }
                "method_declaration" => {
                    return Err(self.err_node(child, "unsupported method declaration"));
                }
                "package_clause" | "import_declaration" => {}
                _ => {
                    return Err(self.err_node(child, "unsupported top-level statement"));
                }
            }
        }
        Ok(())
    }

    fn decl_specs<'t>(&self, decl: Node<'t>) -> Vec<Node<'t>> {
        if decl.kind() == "const_declaration" {
            named_children(decl)
                .into_iter()
                .filter(|c| c.kind() == "const_spec")
                .collect()
        } else if decl.kind() == "var_declaration" {
            let mut out = Vec::new();
            for child in named_children(decl) {
                match child.kind() {
                    "var_spec" => out.push(child),
                    "var_spec_list" => {
                        for inner in named_children(child) {
                            if inner.kind() == "var_spec" {
                                out.push(inner);
                            }
                        }
                    }
                    _ => {}
                }
            }
            out
        } else {
            Vec::new()
        }
    }

    fn type_spec_nodes<'t>(&self, decl: Node<'t>) -> Vec<Node<'t>> {
        let mut out = Vec::new();
        for child in named_children(decl) {
            match child.kind() {
                "type_spec" | "type_alias" => out.push(child),
                _ => {
                    for inner in named_children(child) {
                        if inner.kind() == "type_spec" || inner.kind() == "type_alias" {
                            out.push(inner);
                        }
                    }
                }
            }
        }
        out
    }

    fn collect_type_decls(&mut self, root: Node) -> Result<(), String> {
        for child in named_children(root) {
            if child.kind() != "type_declaration" {
                continue;
            }
            for spec in self.type_spec_nodes(child) {
                let name_node = match spec.child_by_field_name("name") {
                    Some(n) => n,
                    None => return Err(self.err_node(spec, "missing type name")),
                };
                let name = self.text(name_node).to_string();
                let ty_node = match spec.child_by_field_name("type") {
                    Some(n) => n,
                    None => return Err(self.err_node(spec, "unsupported type declaration")),
                };
                let ty = self.parse_type(ty_node)?;
                self.type_decls.insert(name, ty);
            }
        }
        Ok(())
    }

    fn parse_type(&mut self, node: Node) -> Result<Ty, String> {
        match node.kind() {
            "type_identifier" | "identifier" => {
                let name = self.text(node);
                if let Some(ty) = self.type_decls.get(name) {
                    return Ok(ty.clone());
                }
                if is_basic_type(name) {
                    Ok(Ty::Basic(name.to_string()))
                } else {
                    Err(self.err_node(node, format!("unsupported type {}", name)))
                }
            }
            "parenthesized_type" => {
                if let Some(inner) = node.named_child(0) {
                    self.parse_type(inner)
                } else {
                    Err(self.err_node(node, "invalid type"))
                }
            }
            "slice_type" => {
                let elem = node
                    .child_by_field_name("element")
                    .ok_or_else(|| self.err_node(node, "invalid slice type"))?;
                Ok(Ty::Slice(Box::new(self.parse_type(elem)?)))
            }
            "array_type" => {
                let len_node = node
                    .child_by_field_name("length")
                    .ok_or_else(|| self.err_node(node, "invalid array type"))?;
                let elem_node = node
                    .child_by_field_name("element")
                    .ok_or_else(|| self.err_node(node, "invalid array type"))?;
                let len_val = match self.eval_const(len_node, None)? {
                    Some((CVal::Int(v), _)) if v >= 0 => v as usize,
                    _ => return Err(self.err_node(len_node, "array length must be a non-negative constant")),
                };
                let elem = self.parse_type(elem_node)?;
                Ok(Ty::Array(len_val, Box::new(elem)))
            }
            "implicit_length_array_type" => {
                let elem_node = node
                    .child_by_field_name("element")
                    .ok_or_else(|| self.err_node(node, "invalid array type"))?;
                let elem = self.parse_type(elem_node)?;
                Ok(Ty::Array(0, Box::new(elem)))
            }
            "pointer_type" => {
                let inner = node
                    .named_child(0)
                    .ok_or_else(|| self.err_node(node, "invalid pointer type"))?;
                Ok(Ty::Pointer(Box::new(self.parse_type(inner)?)))
            }
            "function_type" => {
                let params_node = node
                    .child_by_field_name("parameters")
                    .ok_or_else(|| self.err_node(node, "invalid function type"))?;
                let params = self.parse_param_list(params_node)?;
                let results = match node.child_by_field_name("result") {
                    Some(r) => self.parse_results_node(r)?,
                    None => Vec::new(),
                };
                let param_tys = params.iter().map(|p| p.ty.clone()).collect();
                let result_tys = results.iter().map(|r| r.1.clone()).collect();
                Ok(Ty::Func(Box::new(FuncSig {
                    params: param_tys,
                    results: result_tys,
                })))
            }
            "map_type" => Err(self.err_node(node, "unsupported map type")),
            "struct_type" => Err(self.err_node(node, "unsupported struct type")),
            "interface_type" => Err(self.err_node(node, "unsupported interface type")),
            "channel_type" => Err(self.err_node(node, "unsupported channel type")),
            "variadic_parameter_declaration" => {
                Err(self.err_node(node, "unsupported variadic parameter"))
            }
            "qualified_type" => Err(self.err_node(node, "unsupported qualified type")),
            "generic_type" => Err(self.err_node(node, "unsupported generic type")),
            _ => Err(self.err_node(node, format!("unsupported type syntax ({})", node.kind()))),
        }
    }

    fn parse_param_list(&mut self, list: Node) -> Result<Vec<ParsedParam>, String> {
        let mut params = Vec::new();
        for child in named_children(list) {
            match child.kind() {
                "parameter_declaration" => {
                    let name_nodes = field_children(child, "name");
                    let ty_node = child.child_by_field_name("type");
                    match (name_nodes.is_empty(), ty_node) {
                        (false, Some(ty_node)) => {
                            let ty = self.parse_type(ty_node)?;
                            for n in name_nodes {
                                let name = self.text(n).to_string();
                                params.push(ParsedParam {
                                    name: Some(name),
                                    ty: ty.clone(),
                                    line: self.line(n),
                                });
                            }
                        }
                        (true, Some(ty_node)) => {
                            let ty = self.parse_type(ty_node)?;
                            params.push(ParsedParam {
                                name: None,
                                ty,
                                line: self.line(child),
                            });
                        }
                        (false, None) => {
                            // A bare type in parameter position may be parsed as a
                            // parameter_declaration with no explicit type field.
                            let ty = self.parse_type(child)?;
                            params.push(ParsedParam {
                                name: None,
                                ty,
                                line: self.line(child),
                            });
                        }
                        (true, None) => {
                            return Err(self.err_node(child, "invalid parameter declaration"));
                        }
                    }
                }
                "variadic_parameter_declaration" => {
                    return Err(self.err_node(child, "unsupported variadic parameter"));
                }
                _ => {
                    let ty = self.parse_type(child)?;
                    params.push(ParsedParam {
                        name: None,
                        ty,
                        line: self.line(child),
                    });
                }
            }
        }
        Ok(params)
    }

    fn parse_results_node(&mut self, node: Node) -> Result<Vec<(String, Ty, usize)>, String> {
        let mut results = Vec::new();
        if node.kind() == "parameter_list" {
            for child in named_children(node) {
                match child.kind() {
                    "parameter_declaration" => {
                        let name_nodes = field_children(child, "name");
                        let ty_node = child.child_by_field_name("type");
                        match (name_nodes.is_empty(), ty_node) {
                            (false, Some(ty_node)) => {
                                let ty = self.parse_type(ty_node)?;
                                for n in name_nodes {
                                    results.push((
                                        self.text(n).to_string(),
                                        ty.clone(),
                                        self.line(n),
                                    ));
                                }
                            }
                            (true, Some(ty_node)) => {
                                let ty = self.parse_type(ty_node)?;
                                results.push((String::new(), ty, self.line(child)));
                            }
                            (false, None) => {
                                let ty = self.parse_type(child)?;
                                results.push((String::new(), ty, self.line(child)));
                            }
                            (true, None) => {
                                return Err(self.err_node(child, "invalid result declaration"));
                            }
                        }
                    }
                    "variadic_parameter_declaration" => {
                        return Err(self.err_node(child, "unsupported variadic parameter"));
                    }
                    _ => {
                        let ty = self.parse_type(child)?;
                        results.push((String::new(), ty, self.line(child)));
                    }
                }
            }
        } else {
            let ty = self.parse_type(node)?;
            results.push((String::new(), ty, self.line(node)));
        }
        Ok(results)
    }

    fn parse_signature(&mut self, node: Node) -> Result<ParsedSig, String> {
        if node.child_by_field_name("type_parameters").is_some() {
            return Err(self.err_node(node, "unsupported generic function"));
        }
        let params_node = node
            .child_by_field_name("parameters")
            .ok_or_else(|| self.err_node(node, "missing parameter list"))?;
        let params = self.parse_param_list(params_node)?;
        let results = match node.child_by_field_name("result") {
            Some(r) => self.parse_results_node(r)?,
            None => Vec::new(),
        };
        let mut seen: HashMap<String, ()> = HashMap::new();
        for p in &params {
            if let Some(name) = &p.name {
                if name != "_" {
                    if seen.contains_key(name) {
                        return Err(self.err_line(
                            p.line,
                            format!("{} redeclared in this block", name),
                        ));
                    }
                    seen.insert(name.clone(), ());
                }
            }
        }
        for (name, _, line) in &results {
            if !name.is_empty() && name != "_" {
                if seen.contains_key(name) {
                    return Err(self.err_line(
                        *line,
                        format!("{} redeclared in this block", name),
                    ));
                }
                seen.insert(name.clone(), ());
            }
        }
        Ok(ParsedSig { params, results })
    }

    fn register_function_decl(&mut self, node: Node) -> Result<(), String> {
        let name_node = node
            .child_by_field_name("name")
            .ok_or_else(|| self.err_node(node, "missing function name"))?;
        let name = self.text(name_node).to_string();
        if name == "init" {
            return Ok(());
        }
        let sig = self.parse_signature(node)?;
        let sig_ty = FuncSig {
            params: sig.params.iter().map(|p| p.ty.clone()).collect(),
            results: sig.results.iter().map(|r| r.1.clone()).collect(),
        };
        self.globals.insert(
            name.clone(),
            Symbol {
                runtime_name: name,
                ty: Ty::Func(Box::new(sig_ty)),
                kind: SymKind::Func,
                cval: None,
            },
        );
        Ok(())
    }

    fn collect_stmts<'t>(&self, node: Node<'t>) -> Vec<Node<'t>> {
        let mut out = Vec::new();
        for child in named_children(node) {
            match child.kind() {
                "statement_list" => out.extend(self.collect_stmts(child)),
                "comment" => {}
                _ => out.push(child),
            }
        }
        out
    }

    fn parse_int_u128(text: &str) -> Option<u128> {
        let cleaned: String = text.chars().filter(|c| *c != '_').collect();
        if cleaned.is_empty() {
            return None;
        }
        if let Some(rest) = cleaned.strip_prefix("0x").or_else(|| cleaned.strip_prefix("0X")) {
            return u128::from_str_radix(rest, 16).ok();
        }
        if let Some(rest) = cleaned.strip_prefix("0b").or_else(|| cleaned.strip_prefix("0B")) {
            return u128::from_str_radix(rest, 2).ok();
        }
        if let Some(rest) = cleaned.strip_prefix("0o").or_else(|| cleaned.strip_prefix("0O")) {
            return u128::from_str_radix(rest, 8).ok();
        }
        if cleaned.len() > 1 && cleaned.starts_with('0') {
            return u128::from_str_radix(&cleaned[1..], 8).ok();
        }
        cleaned.parse::<u128>().ok()
    }

    fn parse_int_literal(&self, node: Node) -> Result<i64, String> {
        let text = self.text(node);
        let val = Self::parse_int_u128(text)
            .ok_or_else(|| self.err_node(node, "integer literal overflow"))?;
        if val > i64::MAX as u128 {
            return Err(self.err_node(node, "integer literal overflow"));
        }
        Ok(val as i64)
    }

    fn parse_float_text(&self, node: Node, text: &str) -> Result<f64, String> {
        let cleaned: String = text.chars().filter(|c| *c != '_').collect();
        if cleaned.starts_with("0x") || cleaned.starts_with("0X") {
            let body = &cleaned[2..];
            let (mant, exp) = if let Some(pos) = body.find(['p', 'P']) {
                (&body[..pos], &body[pos + 1..])
            } else {
                return Err(self.err_node(node, "invalid hexadecimal float literal"));
            };
            let exp: i32 = exp
                .parse()
                .map_err(|_| self.err_node(node, "invalid hexadecimal float exponent"))?;
            let (int_part, frac_part) = match mant.split_once('.') {
                Some((a, b)) => (a, b),
                None => (mant, ""),
            };
            let mut value = 0.0_f64;
            for c in int_part.chars() {
                let d = c
                    .to_digit(16)
                    .ok_or_else(|| self.err_node(node, "invalid hexadecimal float literal"))?;
                value = value * 16.0 + d as f64;
            }
            let mut scale = 1.0 / 16.0;
            for c in frac_part.chars() {
                let d = c
                    .to_digit(16)
                    .ok_or_else(|| self.err_node(node, "invalid hexadecimal float literal"))?;
                value += d as f64 * scale;
                scale /= 16.0;
            }
            Ok(value * 2.0_f64.powi(exp))
        } else {
            let mut normalized = cleaned.clone();
            if normalized.starts_with('.') {
                normalized.insert(0, '0');
            }
            if let Some(dot) = normalized.find('.') {
                let after = &normalized[dot + 1..];
                if after.is_empty() || after.starts_with(['e', 'E']) {
                    normalized.insert(dot + 1, '0');
                }
            }
            normalized
                .parse::<f64>()
                .map_err(|_| self.err_node(node, "invalid float literal"))
        }
    }

    fn parse_escape(&self, node: Node, chars: &[char], idx: &mut usize) -> Result<String, String> {
        // chars[*idx] is the character after the backslash
        if *idx >= chars.len() {
            return Err(self.err_node(node, "invalid escape sequence"));
        }
        let c = chars[*idx];
        *idx += 1;
        let simple = match c {
            'a' => Some('\u{7}'),
            'b' => Some('\u{8}'),
            'f' => Some('\u{c}'),
            'n' => Some('\n'),
            'r' => Some('\r'),
            't' => Some('\t'),
            'v' => Some('\u{b}'),
            '\\' => Some('\\'),
            '\'' => Some('\''),
            '"' => Some('"'),
            _ => None,
        };
        if let Some(ch) = simple {
            return Ok(ch.to_string());
        }
        if c == 'x' || c == 'u' || c == 'U' {
            let count = match c {
                'x' => 2,
                'u' => 4,
                _ => 8,
            };
            let mut val: u32 = 0;
            for _ in 0..count {
                if *idx >= chars.len() {
                    return Err(self.err_node(node, "invalid escape sequence"));
                }
                let h = chars[*idx]
                    .to_digit(16)
                    .ok_or_else(|| self.err_node(node, "invalid escape sequence"))?;
                val = val * 16 + h;
                *idx += 1;
            }
            let ch = char::from_u32(val)
                .ok_or_else(|| self.err_node(node, "invalid unicode escape"))?;
            if c == 'x' {
                // Bytes from \xNN are raw bytes; for ASCII/simple cases this is
                // equivalent to the character itself.
                if val <= 0x7f {
                    return Ok(ch.to_string());
                }
                return Ok(char::from_u32(val).unwrap_or('\u{fffd}').to_string());
            }
            return Ok(ch.to_string());
        }
        if ('0'..='7').contains(&c) {
            let mut val = c.to_digit(8).unwrap();
            for _ in 0..2 {
                if *idx < chars.len() {
                    if let Some(d) = chars[*idx].to_digit(8) {
                        val = val * 8 + d;
                        *idx += 1;
                    } else {
                        break;
                    }
                }
            }
            return Ok(char::from_u32(val)
                .ok_or_else(|| self.err_node(node, "invalid octal escape"))?
                .to_string());
        }
        Err(self.err_node(node, "invalid escape sequence"))
    }

    fn parse_string_literal(&self, node: Node) -> Result<String, String> {
        let text = self.text(node);
        if node.kind() == "raw_string_literal" {
            if text.len() >= 2 && text.starts_with('`') && text.ends_with('`') {
                return Ok(text[1..text.len() - 1].to_string());
            }
            return Err(self.err_node(node, "invalid raw string literal"));
        }
        if text.len() < 2 || !text.starts_with('"') || !text.ends_with('"') {
            return Err(self.err_node(node, "invalid string literal"));
        }
        let inner: Vec<char> = text[1..text.len() - 1].chars().collect();
        let mut out = String::new();
        let mut i = 0;
        while i < inner.len() {
            if inner[i] == '\\' {
                i += 1;
                let esc = self.parse_escape(node, &inner, &mut i)?;
                out.push_str(&esc);
            } else {
                out.push(inner[i]);
                i += 1;
            }
        }
        Ok(out)
    }

    fn parse_rune_literal(&self, node: Node) -> Result<i64, String> {
        let text = self.text(node);
        if text.len() < 3 || !text.starts_with('\'') || !text.ends_with('\'') {
            return Err(self.err_node(node, "invalid rune literal"));
        }
        let inner: Vec<char> = text[1..text.len() - 1].chars().collect();
        if inner.is_empty() {
            return Err(self.err_node(node, "empty rune literal"));
        }
        if inner[0] == '\\' {
            let mut i = 1;
            let s = self.parse_escape(node, &inner, &mut i)?;
            let ch = s.chars().next().unwrap_or('\u{fffd}');
            return Ok(ch as i64);
        }
        Ok(inner[0] as i64)
    }

    fn eval_const(
        &mut self,
        node: Node,
        iota: Option<i64>,
    ) -> Result<Option<(CVal, Ty)>, String> {
        match node.kind() {
            "int_literal" => {
                let v = self.parse_int_literal(node)?;
                Ok(Some((CVal::Int(v), Ty::Basic("int".to_string()))))
            }
            "float_literal" => {
                let v = self.parse_float_text(node, self.text(node))?;
                Ok(Some((CVal::Float(v), Ty::Basic("float64".to_string()))))
            }
            "rune_literal" => {
                let v = self.parse_rune_literal(node)?;
                Ok(Some((CVal::Int(v), Ty::Basic("int".to_string()))))
            }
            "interpreted_string_literal" | "raw_string_literal" => {
                let s = self.parse_string_literal(node)?;
                Ok(Some((CVal::Str(s), Ty::Basic("string".to_string()))))
            }
            "true" => Ok(Some((CVal::Bool(true), Ty::Basic("bool".to_string())))),
            "false" => Ok(Some((CVal::Bool(false), Ty::Basic("bool".to_string())))),
            "nil" => Ok(Some((CVal::Nil, Ty::Nil))),
            "iota" => {
                if let Some(idx) = iota {
                    Ok(Some((CVal::Int(idx), Ty::Basic("int".to_string()))))
                } else {
                    Err(self.err_node(node, "cannot use iota outside const declaration"))
                }
            }
            "identifier" => {
                let name = self.text(node);
                if name == "_" {
                    return Err(self.err_node(node, "cannot use _ as value"));
                }
                match self.lookup(name) {
                    Some(sym) => match sym.kind {
                        SymKind::Const => {
                            if let Some(v) = sym.cval {
                                Ok(Some((v, sym.ty)))
                            } else {
                                Ok(None)
                            }
                        }
                        _ => Ok(None),
                    },
                    None => Err(self.err_node(node, format!("undefined: {}", name))),
                }
            }
            "parenthesized_expression" => {
                if let Some(inner) = node.named_child(0) {
                    self.eval_const(inner, iota)
                } else {
                    Ok(None)
                }
            }
            "unary_expression" => {
                let op_node = node
                    .child_by_field_name("operator")
                    .or_else(|| node.child(0))
                    .ok_or_else(|| self.err_node(node, "invalid unary expression"))?;
                let op = self.text(op_node);
                let operand = node
                    .child_by_field_name("operand")
                    .ok_or_else(|| self.err_node(node, "invalid unary expression"))?;
                if op == "-" && operand.kind() == "int_literal" {
                    let text = self.text(operand);
                    if let Some(u) = Self::parse_int_u128(text) {
                        if u == (1u128 << 63) {
                            return Ok(Some((CVal::Int(i64::MIN), Ty::Basic("int".to_string()))));
                        }
                        if u > i64::MAX as u128 {
                            return Err(self.err_node(operand, "integer literal overflow"));
                        }
                    }
                }
                let val = match self.eval_const(operand, iota)? {
                    Some(v) => v,
                    None => return Ok(None),
                };
                let res = match (op, val.0) {
                    ("+", v @ CVal::Int(_)) => Some((v, val.1)),
                    ("+", v @ CVal::Float(_)) => Some((v, val.1)),
                    ("-", CVal::Int(v)) => match v.checked_neg() {
                        Some(x) => Some((CVal::Int(x), Ty::Basic("int".to_string()))),
                        None => return Err(self.err_node(node, "constant overflow")),
                    },
                    ("-", CVal::Float(v)) => Some((CVal::Float(-v), val.1)),
                    ("!", CVal::Bool(v)) => Some((CVal::Bool(!v), Ty::Basic("bool".to_string()))),
                    ("^", CVal::Int(v)) => Some((CVal::Int(!v), Ty::Basic("int".to_string()))),
                    _ => None,
                };
                match res {
                    Some((v, ty)) => Ok(Some((v, ty))),
                    None => Err(self.err_node(node, "invalid constant unary expression")),
                }
            }
            "binary_expression" => {
                let left = match node.child_by_field_name("left") {
                    Some(n) => n,
                    None => return Ok(None),
                };
                let right = match node.child_by_field_name("right") {
                    Some(n) => n,
                    None => return Ok(None),
                };
                let op = self
                    .text(node.child_by_field_name("operator").unwrap_or(node))
                    .to_string();
                let lv = match self.eval_const(left, iota)? {
                    Some(v) => v,
                    None => return Ok(None),
                };
                let rv = match self.eval_const(right, iota)? {
                    Some(v) => v,
                    None => return Ok(None),
                };
                let res = self.const_binary(node, &op, lv, rv)?;
                Ok(Some(res))
            }
            "type_conversion_expression" => {
                let type_node = match node.child_by_field_name("type") {
                    Some(n) => n,
                    None => return Ok(None),
                };
                let operand = match node.child_by_field_name("operand") {
                    Some(n) => n,
                    None => return Ok(None),
                };
                let ty = self.parse_type(type_node)?;
                let val = match self.eval_const(operand, iota)? {
                    Some(v) => v,
                    None => return Ok(None),
                };
                let converted = self.convert_const(node, val.0, &ty)?;
                match converted {
                    Some(v) => Ok(Some((v, ty))),
                    None => Err(self.err_node(node, "invalid constant conversion")),
                }
            }
            "call_expression" => {
                let func = match node.child_by_field_name("function") {
                    Some(n) => n,
                    None => return Ok(None),
                };
                let name = self.text(func);
                if func.kind() == "identifier" && is_basic_type(name) {
                    let args = match node.child_by_field_name("arguments") {
                        Some(a) => a,
                        None => return Ok(None),
                    };
                    let arg_nodes = named_children(args);
                    if arg_nodes.len() == 1 {
                        let ty = Ty::Basic(name.to_string());
                        let val = match self.eval_const(arg_nodes[0], iota)? {
                            Some(v) => v,
                            None => return Ok(None),
                        };
                        let converted = self.convert_const(node, val.0, &ty)?;
                        return Ok(converted.map(|v| (v, ty)));
                    }
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn const_binary(
        &self,
        node: Node,
        op: &str,
        lv: (CVal, Ty),
        rv: (CVal, Ty),
    ) -> Result<(CVal, Ty), String> {
        let bool_ty = Ty::Basic("bool".to_string());
        let int_ty = Ty::Basic("int".to_string());
        let float_ty = Ty::Basic("float64".to_string());
        let err = |this: &Self, msg: &str| this.err_node(node, msg);
        match (&lv.0, &rv.0) {
            (CVal::Int(a), CVal::Int(b)) => match op {
                "+" => a
                    .checked_add(*b)
                    .map(|v| (CVal::Int(v), int_ty.clone()))
                    .ok_or_else(|| err(self, "constant overflow")),
                "-" => a
                    .checked_sub(*b)
                    .map(|v| (CVal::Int(v), int_ty.clone()))
                    .ok_or_else(|| err(self, "constant overflow")),
                "*" => a
                    .checked_mul(*b)
                    .map(|v| (CVal::Int(v), int_ty.clone()))
                    .ok_or_else(|| err(self, "constant overflow")),
                "/" => {
                    if *b == 0 {
                        Err(err(self, "division by zero"))
                    } else {
                        a.checked_div(*b)
                            .map(|v| (CVal::Int(v), int_ty.clone()))
                            .ok_or_else(|| err(self, "constant overflow"))
                    }
                }
                "%" => {
                    if *b == 0 {
                        Err(err(self, "division by zero"))
                    } else {
                        a.checked_rem(*b)
                            .map(|v| (CVal::Int(v), int_ty.clone()))
                            .ok_or_else(|| err(self, "constant overflow"))
                    }
                }
                "<<" => {
                    if *b < 0 || *b >= 64 {
                        if *b >= 64 && *a == 0 {
                            Ok((CVal::Int(0), int_ty.clone()))
                        } else {
                            Err(err(self, "constant overflow"))
                        }
                    } else {
                        a.checked_shl(*b as u32)
                            .filter(|v| (v >> (*b as u32)) == *a)
                            .map(|v| (CVal::Int(v), int_ty.clone()))
                            .ok_or_else(|| err(self, "constant overflow"))
                    }
                }
                ">>" => {
                    if *b < 0 {
                        Err(err(self, "negative shift count"))
                    } else if *b >= 64 {
                        Ok((CVal::Int(if *a < 0 { -1 } else { 0 }), int_ty.clone()))
                    } else {
                        Ok((CVal::Int(*a >> (*b as u32)), int_ty.clone()))
                    }
                }
                "&" => Ok((CVal::Int(a & b), int_ty.clone())),
                "|" => Ok((CVal::Int(a | b), int_ty.clone())),
                "^" => Ok((CVal::Int(a ^ b), int_ty.clone())),
                "&^" => Ok((CVal::Int(a & !b), int_ty.clone())),
                "==" => Ok((CVal::Bool(a == b), bool_ty)),
                "!=" => Ok((CVal::Bool(a != b), bool_ty)),
                "<" => Ok((CVal::Bool(a < b), bool_ty)),
                "<=" => Ok((CVal::Bool(a <= b), bool_ty)),
                ">" => Ok((CVal::Bool(a > b), bool_ty)),
                ">=" => Ok((CVal::Bool(a >= b), bool_ty)),
                _ => Err(err(self, "invalid constant binary expression")),
            },
            (CVal::Float(_), CVal::Float(_))
            | (CVal::Int(_), CVal::Float(_))
            | (CVal::Float(_), CVal::Int(_)) => {
                let a = match lv.0 {
                    CVal::Int(v) => v as f64,
                    CVal::Float(v) => v,
                    _ => unreachable!(),
                };
                let b = match rv.0 {
                    CVal::Int(v) => v as f64,
                    CVal::Float(v) => v,
                    _ => unreachable!(),
                };
                match op {
                    "+" => Ok((CVal::Float(a + b), float_ty)),
                    "-" => Ok((CVal::Float(a - b), float_ty)),
                    "*" => Ok((CVal::Float(a * b), float_ty)),
                    "/" => {
                        if b == 0.0 {
                            Err(err(self, "division by zero"))
                        } else {
                            Ok((CVal::Float(a / b), float_ty))
                        }
                    }
                    "==" => Ok((CVal::Bool(a == b), bool_ty)),
                    "!=" => Ok((CVal::Bool(a != b), bool_ty)),
                    "<" => Ok((CVal::Bool(a < b), bool_ty)),
                    "<=" => Ok((CVal::Bool(a <= b), bool_ty)),
                    ">" => Ok((CVal::Bool(a > b), bool_ty)),
                    ">=" => Ok((CVal::Bool(a >= b), bool_ty)),
                    _ => Err(err(self, "invalid constant binary expression")),
                }
            }
            (CVal::Str(a), CVal::Str(b)) => match op {
                "+" => Ok((CVal::Str(format!("{}{}", a, b)), Ty::Basic("string".to_string()))),
                "==" => Ok((CVal::Bool(a == b), bool_ty)),
                "!=" => Ok((CVal::Bool(a != b), bool_ty)),
                "<" => Ok((CVal::Bool(a < b), bool_ty)),
                "<=" => Ok((CVal::Bool(a <= b), bool_ty)),
                ">" => Ok((CVal::Bool(a > b), bool_ty)),
                ">=" => Ok((CVal::Bool(a >= b), bool_ty)),
                _ => Err(err(self, "invalid constant binary expression")),
            },
            (CVal::Bool(a), CVal::Bool(b)) => match op {
                "&&" => Ok((CVal::Bool(*a && *b), bool_ty)),
                "||" => Ok((CVal::Bool(*a || *b), bool_ty)),
                "==" => Ok((CVal::Bool(a == b), bool_ty)),
                "!=" => Ok((CVal::Bool(a != b), bool_ty)),
                _ => Err(err(self, "invalid constant binary expression")),
            },
            (CVal::Nil, CVal::Nil) => match op {
                "==" => Ok((CVal::Bool(true), bool_ty)),
                "!=" => Ok((CVal::Bool(false), bool_ty)),
                _ => Err(err(self, "invalid constant binary expression")),
            },
            _ => Err(err(self, "invalid constant binary expression")),
        }
    }

    fn convert_const(
        &self,
        node: Node,
        val: CVal,
        target: &Ty,
    ) -> Result<Option<CVal>, String> {
        match target {
            Ty::Basic(name) if is_integer_basic(name) => match val {
                CVal::Int(v) => Ok(Some(CVal::Int(v))),
                CVal::Float(v) => {
                    if v.is_finite() && v.fract() == 0.0 && v >= i64::MIN as f64 && v <= i64::MAX as f64 {
                        Ok(Some(CVal::Int(v as i64)))
                    } else {
                        Err(self.err_node(node, "constant value cannot be converted to integer"))
                    }
                }
                _ => Err(self.err_node(node, "constant value cannot be converted to integer")),
            },
            Ty::Basic(name) if is_float_basic(name) => match val {
                CVal::Int(v) => Ok(Some(CVal::Float(v as f64))),
                CVal::Float(v) => Ok(Some(CVal::Float(v))),
                _ => Err(self.err_node(node, "constant value cannot be converted to float")),
            },
            Ty::Basic(name) if name == "string" => match val {
                CVal::Str(s) => Ok(Some(CVal::Str(s))),
                _ => Err(self.err_node(node, "constant value cannot be converted to string")),
            },
            Ty::Basic(name) if name == "bool" => match val {
                CVal::Bool(b) => Ok(Some(CVal::Bool(b))),
                _ => Err(self.err_node(node, "constant value cannot be converted to bool")),
            },
            _ => match val {
                CVal::Nil => Ok(Some(CVal::Nil)),
                _ => Ok(None),
            },
        }
    }

    fn compile_expr_expect(
        &mut self,
        node: Node,
        expected: Option<&Ty>,
    ) -> Result<ExprVal, String> {
        if let Some(ty) = expected {
            if ty.is_numeric() || ty.is_string() || ty.is_bool() {
                if let Some((val, _)) = self.eval_const(node, None)? {
                    if let Some(converted) = self.convert_const(node, val, ty)? {
                        self.emit(Instr::Push(converted.literal()));
                        return Ok(ExprVal::single(ty.clone()));
                    }
                }
            }
        }
        self.compile_expr(node)
    }

    fn compile_const_decl(&mut self, decl: Node, global: bool) -> Result<(), String> {
        let specs = self.decl_specs(decl);
        let mut prev_exprs: Vec<Node> = Vec::new();
        let mut prev_type: Option<Node> = None;
        for (idx, spec) in specs.iter().enumerate() {
            let spec = *spec;
            let names_nodes = field_children(spec, "name");
            let type_node = spec.child_by_field_name("type");
            let value_node = spec.child_by_field_name("value");
            let exprs: Vec<Node>;
            let effective_type: Option<Node>;
            if let Some(vn) = value_node {
                exprs = named_children(vn);
                effective_type = type_node;
                prev_exprs = exprs.clone();
                prev_type = type_node;
            } else {
                if prev_exprs.is_empty() {
                    return Err(self.err_node(spec, "missing init expr for const declaration"));
                }
                exprs = prev_exprs.clone();
                effective_type = type_node.or(prev_type);
            }
            if exprs.len() != names_nodes.len() {
                return Err(self.err_line(
                    self.line(spec),
                    format!(
                        "assignment mismatch: {} variables but {} values",
                        names_nodes.len(),
                        exprs.len()
                    ),
                ));
            }
            let declared_ty = match effective_type {
                Some(t) => Some(self.parse_type(t)?),
                None => None,
            };
            let mut values: Vec<(CVal, Ty)> = Vec::new();
            for expr in &exprs {
                let evaluated = match self.eval_const(*expr, Some(idx as i64))? {
                    Some(v) => v,
                    None => {
                        return Err(self.err_node(
                            *expr,
                            "const initializer is not a constant expression",
                        ));
                    }
                };
                let (val, ty) = if let Some(dt) = &declared_ty {
                    let converted = self
                        .convert_const(*expr, evaluated.0, dt)?
                        .ok_or_else(|| {
                            self.err_node(*expr, "constant value has incompatible type")
                        })?;
                    (converted, dt.clone())
                } else {
                    let vt = evaluated.1.clone();
                    (evaluated.0, vt)
                };
                values.push((val, ty));
            }
            // Declare symbols after evaluating the initializer.
            for (name_node, (val, ty)) in names_nodes.iter().zip(values.iter()) {
                let name = self.text(*name_node);
                if name == "_" {
                    continue;
                }
                let sym = Symbol {
                    runtime_name: name.to_string(),
                    ty: ty.clone(),
                    kind: SymKind::Const,
                    cval: Some(val.clone()),
                };
                if global {
                    self.declare_global_symbol(name, sym, self.line(*name_node))?;
                } else {
                    self.declare_symbol(name, sym, self.line(*name_node))?;
                }
            }
            for (val, _) in &values {
                self.emit(Instr::Push(val.literal()));
            }
            let names: Vec<String> = names_nodes
                .iter()
                .map(|n| self.text(*n).to_string())
                .collect();
            self.emit(Instr::Bind(names, true));
        }
        Ok(())
    }

    fn ensure_single(&self, node: Node, ev: &ExprVal) -> Result<(), String> {
        if ev.count == 0 {
            return Err(self.err_node(
                node,
                format!("{} (no value) used as value", self.text(node)),
            ));
        }
        if ev.count > 1 {
            return Err(self.err_node(
                node,
                format!("multiple-value {} in single-value context", self.text(node)),
            ));
        }
        Ok(())
    }

    fn selector_path(&self, node: Node) -> Option<String> {
        match node.kind() {
            "identifier" => Some(self.text(node).to_string()),
            "selector_expression" => {
                let operand = node.child_by_field_name("operand")?;
                let field = node.child_by_field_name("field")?;
                let base = self.selector_path(operand)?;
                Some(format!("{}.{}", base, self.text(field)))
            }
            _ => None,
        }
    }

    fn is_predeclared_function(&self, name: &str) -> bool {
        matches!(
            name,
            "len"
                | "cap"
                | "append"
                | "make"
                | "new"
                | "copy"
                | "println"
                | "print"
                | "panic"
                | "recover"
                | "delete"
                | "close"
                | "complex"
                | "real"
                | "imag"
        ) || is_basic_type(name)
    }

    fn compile_expr(&mut self, node: Node) -> Result<ExprVal, String> {
        match node.kind() {
            "identifier" => {
                let name = self.text(node);
                if name == "_" {
                    return Err(self.err_node(node, "cannot use _ as value"));
                }
                if let Some(sym) = self.lookup(name) {
                    match sym.kind {
                        SymKind::Const => {
                            let cval = sym
                                .cval
                                .ok_or_else(|| self.err_node(node, "invalid constant"))?;
                            self.emit(Instr::Push(cval.literal()));
                            Ok(ExprVal::single(sym.ty))
                        }
                        SymKind::Var | SymKind::Func => {
                            self.emit(Instr::Load(sym.runtime_name));
                            Ok(ExprVal::single(sym.ty))
                        }
                        SymKind::Type => Err(self.err_node(
                            node,
                            format!("{} is a type, not an expression", name),
                        )),
                    }
                } else if self.is_predeclared_function(name) {
                    self.emit(Instr::Load(name.to_string()));
                    Ok(ExprVal::single(Ty::Unknown))
                } else {
                    Err(self.err_node(node, format!("undefined: {}", name)))
                }
            }
            "int_literal" => {
                let v = self.parse_int_literal(node)?;
                self.emit(Instr::Push(Literal::Int(v)));
                Ok(ExprVal::single(Ty::Basic("int".to_string())))
            }
            "float_literal" => {
                let v = self.parse_float_text(node, self.text(node))?;
                self.emit(Instr::Push(Literal::Float(v)));
                Ok(ExprVal::single(Ty::Basic("float64".to_string())))
            }
            "rune_literal" => {
                let v = self.parse_rune_literal(node)?;
                self.emit(Instr::Push(Literal::Int(v)));
                Ok(ExprVal::single(Ty::Basic("int".to_string())))
            }
            "interpreted_string_literal" | "raw_string_literal" => {
                let s = self.parse_string_literal(node)?;
                self.emit(Instr::Push(Literal::Str(s)));
                Ok(ExprVal::single(Ty::Basic("string".to_string())))
            }
            "true" => {
                self.emit(Instr::Push(Literal::Bool(true)));
                Ok(ExprVal::single(Ty::Basic("bool".to_string())))
            }
            "false" => {
                self.emit(Instr::Push(Literal::Bool(false)));
                Ok(ExprVal::single(Ty::Basic("bool".to_string())))
            }
            "nil" => {
                self.emit(Instr::Push(Literal::Nil));
                Ok(ExprVal::single(Ty::Nil))
            }
            "iota" => Err(self.err_node(node, "cannot use iota outside const declaration")),
            "parenthesized_expression" => {
                let inner = node
                    .named_child(0)
                    .ok_or_else(|| self.err_node(node, "invalid parenthesized expression"))?;
                self.compile_expr(inner)
            }
            "unary_expression" => self.compile_unary(node),
            "binary_expression" => self.compile_binary(node),
            "call_expression" => self.compile_call(node),
            "type_conversion_expression" => self.compile_type_conversion(node),
            "composite_literal" => self.compile_composite(node),
            "func_literal" => self.compile_func_literal_expr(node),
            "index_expression" => self.compile_index(node),
            "slice_expression" => self.compile_slice(node),
            "selector_expression" => {
                let path = self
                    .selector_path(node)
                    .ok_or_else(|| self.err_node(node, "unsupported selector expression"))?;
                self.emit(Instr::Load(path));
                Ok(ExprVal::single(Ty::Unknown))
            }
            "type_assertion_expression" => {
                Err(self.err_node(node, "unsupported type assertion"))
            }
            "imaginary_literal" => Err(self.err_node(node, "unsupported imaginary literal")),
            _ => Err(self.err_node(
                node,
                format!("unsupported expression ({})", node.kind()),
            )),
        }
    }

    fn compile_unary(&mut self, node: Node) -> Result<ExprVal, String> {
        let op_node = node
            .child_by_field_name("operator")
            .or_else(|| node.child(0))
            .ok_or_else(|| self.err_node(node, "invalid unary expression"))?;
        let op = self.text(op_node).to_string();
        let operand = node
            .child_by_field_name("operand")
            .ok_or_else(|| self.err_node(node, "invalid unary expression"))?;
        if (op == "-" || op == "+") && operand.kind() == "int_literal" {
            let text = self.text(operand);
            let u = Self::parse_int_u128(text)
                .ok_or_else(|| self.err_node(operand, "integer literal overflow"))?;
            if op == "-" && u == (1u128 << 63) {
                self.emit(Instr::Push(Literal::Int(i64::MIN)));
                return Ok(ExprVal::single(Ty::Basic("int".to_string())));
            }
            if u > i64::MAX as u128 {
                return Err(self.err_node(operand, "integer literal overflow"));
            }
            let v = u as i64;
            let signed = if op == "-" { -v } else { v };
            self.emit(Instr::Push(Literal::Int(signed)));
            return Ok(ExprVal::single(Ty::Basic("int".to_string())));
        }
        if (op == "-" || op == "+") && operand.kind() == "float_literal" {
            let v = self.parse_float_text(operand, self.text(operand))?;
            let signed = if op == "-" { -v } else { v };
            self.emit(Instr::Push(Literal::Float(signed)));
            return Ok(ExprVal::single(Ty::Basic("float64".to_string())));
        }
        let ev = self.compile_expr(operand)?;
        self.ensure_single(operand, &ev)?;
        self.emit(Instr::Unary(op.clone()));
        let ty = if op == "!" {
            Ty::Basic("bool".to_string())
        } else if op == "^" {
            if ev.ty == Ty::Unknown {
                Ty::Basic("int".to_string())
            } else {
                ev.ty
            }
        } else {
            ev.ty
        };
        Ok(ExprVal::single(ty))
    }

    fn binary_result_ty(op: &str, left: &Ty, right: &Ty) -> Ty {
        match op {
            "==" | "!=" | "<" | "<=" | ">" | ">=" | "&&" | "||" => {
                Ty::Basic("bool".to_string())
            }
            "<<" | ">>" => {
                if left == &Ty::Unknown {
                    Ty::Basic("int".to_string())
                } else {
                    left.clone()
                }
            }
            "+" => {
                if left.is_string() || right.is_string() {
                    Ty::Basic("string".to_string())
                } else if left.is_float() {
                    left.clone()
                } else if right.is_float() {
                    right.clone()
                } else if left != &Ty::Unknown {
                    left.clone()
                } else if right != &Ty::Unknown {
                    right.clone()
                } else {
                    Ty::Basic("int".to_string())
                }
            }
            "-" | "*" | "/" | "%" | "&" | "|" | "^" | "&^" => {
                if left.is_float() {
                    left.clone()
                } else if right.is_float() {
                    right.clone()
                } else if left != &Ty::Unknown {
                    left.clone()
                } else if right != &Ty::Unknown {
                    right.clone()
                } else {
                    Ty::Basic("int".to_string())
                }
            }
            _ => Ty::Unknown,
        }
    }

    fn compile_binary(&mut self, node: Node) -> Result<ExprVal, String> {
        let left = node
            .child_by_field_name("left")
            .ok_or_else(|| self.err_node(node, "invalid binary expression"))?;
        let right = node
            .child_by_field_name("right")
            .ok_or_else(|| self.err_node(node, "invalid binary expression"))?;
        let op_node = node
            .child_by_field_name("operator")
            .ok_or_else(|| self.err_node(node, "invalid binary expression"))?;
        let op = self.text(op_node).to_string();
        if op == "&&" {
            let lv = self.compile_expr(left)?;
            self.ensure_single(left, &lv)?;
            let jf_left = self.emit_jump_false_placeholder();
            let rv = self.compile_expr(right)?;
            self.ensure_single(right, &rv)?;
            let jf_right = self.emit_jump_false_placeholder();
            self.emit(Instr::Push(Literal::Bool(true)));
            let j_end = self.emit_jump_placeholder();
            self.patch_here(jf_left);
            self.patch_here(jf_right);
            self.emit(Instr::Push(Literal::Bool(false)));
            self.patch_here(j_end);
            return Ok(ExprVal::single(Ty::Basic("bool".to_string())));
        }
        if op == "||" {
            let lv = self.compile_expr(left)?;
            self.ensure_single(left, &lv)?;
            let jf_left = self.emit_jump_false_placeholder();
            self.emit(Instr::Push(Literal::Bool(true)));
            let j_end_true = self.emit_jump_placeholder();
            self.patch_here(jf_left);
            let rv = self.compile_expr(right)?;
            self.ensure_single(right, &rv)?;
            let jf_right = self.emit_jump_false_placeholder();
            self.emit(Instr::Push(Literal::Bool(true)));
            let j_end_true2 = self.emit_jump_placeholder();
            self.patch_here(jf_right);
            self.emit(Instr::Push(Literal::Bool(false)));
            let end = self.code.len();
            self.patch_jump(j_end_true, end);
            self.patch_jump(j_end_true2, end);
            return Ok(ExprVal::single(Ty::Basic("bool".to_string())));
        }
        let lv = self.compile_expr(left)?;
        self.ensure_single(left, &lv)?;
        let rv = self.compile_expr(right)?;
        self.ensure_single(right, &rv)?;
        self.emit(Instr::Binary(op.clone()));
        let ty = Self::binary_result_ty(&op, &lv.ty, &rv.ty);
        Ok(ExprVal::single(ty))
    }

    fn compile_type_conversion(&mut self, node: Node) -> Result<ExprVal, String> {
        let type_node = node
            .child_by_field_name("type")
            .ok_or_else(|| self.err_node(node, "invalid type conversion"))?;
        let operand = node
            .child_by_field_name("operand")
            .ok_or_else(|| self.err_node(node, "invalid type conversion"))?;
        let ty = self.parse_type(type_node)?;
        self.emit(Instr::Load(ty.source()));
        let ev = self.compile_expr(operand)?;
        self.ensure_single(operand, &ev)?;
        self.emit(Instr::Call(1));
        Ok(ExprVal::single(ty))
    }

    fn emit_zero_for_ty(&mut self, ty: &Ty) {
        match ty {
            Ty::Basic(name) if is_integer_basic(name) => {
                self.emit(Instr::Push(Literal::Int(0)));
            }
            Ty::Basic(name) if is_float_basic(name) => {
                self.emit(Instr::Push(Literal::Float(0.0)));
            }
            Ty::Basic(name) if name == "bool" => {
                self.emit(Instr::Push(Literal::Bool(false)));
            }
            Ty::Basic(name) if name == "string" => {
                self.emit(Instr::Push(Literal::Str(String::new())));
            }
            _ => {
                self.emit(Instr::Zero(ty.source()));
            }
        }
    }

    fn unwrap_literal_element<'t>(&self, mut node: Node<'t>) -> Node<'t> {
        loop {
            if node.kind() == "literal_element" {
                if let Some(inner) = node.named_child(0) {
                    node = inner;
                    continue;
                }
            }
            break;
        }
        node
    }

    fn compile_composite(&mut self, node: Node) -> Result<ExprVal, String> {
        let type_node = node
            .child_by_field_name("type")
            .ok_or_else(|| self.err_node(node, "invalid composite literal"))?;
        let body = node
            .child_by_field_name("body")
            .ok_or_else(|| self.err_node(node, "invalid composite literal"))?;
        let implicit = type_node.kind() == "implicit_length_array_type";
        let ty = self.parse_type(type_node)?;
        self.compile_composite_with_type(node, ty, implicit, body)
    }

    fn compile_composite_with_type(
        &mut self,
        node: Node,
        ty: Ty,
        implicit: bool,
        body: Node,
    ) -> Result<ExprVal, String> {
        let (elem_ty, array_len, is_slice) = match &ty {
            Ty::Slice(elem) => ((**elem).clone(), None, true),
            Ty::Array(n, elem) => ((**elem).clone(), Some(*n), false),
            Ty::Basic(name) if name == "map" => {
                return Err(self.err_node(node, "unsupported map literal"));
            }
            _ => return Err(self.err_node(node, "unsupported composite literal type")),
        };
        let mut entries: Vec<(usize, Node)> = Vec::new();
        let mut next_index: usize = 0;
        for raw in named_children(body) {
            if raw.kind() == "comment" {
                continue;
            }
            if raw.kind() == "keyed_element" {
                let key_node = raw
                    .child_by_field_name("key")
                    .ok_or_else(|| self.err_node(raw, "invalid keyed element"))?;
                let key_unwrapped = self.unwrap_literal_element(key_node);
                let key_val = match self.eval_const(key_unwrapped, None)? {
                    Some((CVal::Int(v), _)) if v >= 0 => v as usize,
                    _ => {
                        return Err(self.err_node(
                            key_unwrapped,
                            "array/slice index must be a non-negative integer constant",
                        ));
                    }
                };
                let val_node = raw
                    .child_by_field_name("value")
                    .ok_or_else(|| self.err_node(raw, "invalid keyed element"))?;
                let val_unwrapped = self.unwrap_literal_element(val_node);
                entries.push((key_val, val_unwrapped));
                next_index = key_val + 1;
            } else {
                let unwrapped = self.unwrap_literal_element(raw);
                entries.push((next_index, unwrapped));
                next_index += 1;
            }
        }
        let max_index_plus_one = entries.iter().map(|(i, _)| *i + 1).max().unwrap_or(0);
        let length = if is_slice {
            max_index_plus_one
        } else if implicit {
            max_index_plus_one
        } else {
            let n = array_len.unwrap_or(0);
            for (idx, _) in &entries {
                if *idx >= n {
                    return Err(self.err_node(node, "array index out of bounds"));
                }
            }
            n
        };
        let normalized_ty = if is_slice {
            Ty::Slice(Box::new(elem_ty.clone()))
        } else {
            Ty::Array(length, Box::new(elem_ty.clone()))
        };
        let mut slots: Vec<Option<Node>> = vec![None; length];
        for (idx, val) in entries {
            if idx >= length {
                return Err(self.err_node(node, "composite literal index out of bounds"));
            }
            slots[idx] = Some(val);
        }
        for slot in slots {
            match slot {
                Some(val_node) => {
                    if val_node.kind() == "literal_value" {
                        let ev = self.compile_composite_with_type(
                            val_node,
                            elem_ty.clone(),
                            false,
                            val_node,
                        )?;
                        let _ = ev;
                    } else {
                        let ev = self.compile_expr_expect(val_node, Some(&elem_ty))?;
                        self.ensure_single(val_node, &ev)?;
                    }
                }
                None => self.emit_zero_for_ty(&elem_ty),
            }
        }
        self.emit(Instr::List(normalized_ty.source(), length));
        Ok(ExprVal::single(normalized_ty))
    }

    fn compile_index(&mut self, node: Node) -> Result<ExprVal, String> {
        let operand = node
            .child_by_field_name("operand")
            .ok_or_else(|| self.err_node(node, "invalid index expression"))?;
        let index = node
            .child_by_field_name("index")
            .ok_or_else(|| self.err_node(node, "invalid index expression"))?;
        let base = self.compile_expr(operand)?;
        self.ensure_single(operand, &base)?;
        let idx = self.compile_expr(index)?;
        self.ensure_single(index, &idx)?;
        self.emit(Instr::Index);
        let ty = match &base.ty {
            Ty::Slice(elem) => (**elem).clone(),
            Ty::Array(_, elem) => (**elem).clone(),
            Ty::Pointer(elem) => (**elem).clone(),
            Ty::Basic(name) if name == "string" => Ty::Basic("byte".to_string()),
            _ => Ty::Unknown,
        };
        Ok(ExprVal::single(ty))
    }

    fn compile_slice(&mut self, node: Node) -> Result<ExprVal, String> {
        if node.child_by_field_name("capacity").is_some() {
            return Err(self.err_node(node, "unsupported three-index slice expression"));
        }
        let operand = node
            .child_by_field_name("operand")
            .ok_or_else(|| self.err_node(node, "invalid slice expression"))?;
        let base = self.compile_expr(operand)?;
        self.ensure_single(operand, &base)?;
        if let Some(start) = node.child_by_field_name("start") {
            let ev = self.compile_expr_expect(start, Some(&Ty::Basic("int".to_string())))?;
            self.ensure_single(start, &ev)?;
        } else {
            self.emit(Instr::Push(Literal::Nil));
        }
        if let Some(end) = node.child_by_field_name("end") {
            let ev = self.compile_expr_expect(end, Some(&Ty::Basic("int".to_string())))?;
            self.ensure_single(end, &ev)?;
        } else {
            self.emit(Instr::Push(Literal::Nil));
        }
        self.emit(Instr::Slice);
        let ty = match base.ty {
            Ty::Slice(elem) => Ty::Slice(elem),
            Ty::Array(_, elem) => Ty::Slice(elem),
            Ty::Pointer(elem) => Ty::Slice(elem),
            Ty::Basic(name) if name == "string" => Ty::Basic("string".to_string()),
            _ => Ty::Unknown,
        };
        Ok(ExprVal::single(ty))
    }

    fn call_arg_nodes<'t>(&self, args_node: Node<'t>) -> Result<Vec<Node<'t>>, String> {
        let mut out = Vec::new();
        for child in named_children(args_node) {
            if child.kind() == "comment" {
                continue;
            }
            if child.kind() == "variadic_argument" {
                return Err(self.err_node(child, "unsupported variadic call"));
            }
            out.push(child);
        }
        Ok(out)
    }

    fn compile_call(&mut self, node: Node) -> Result<ExprVal, String> {
        let (argc, res) = self.compile_call_parts(node)?;
        self.emit(Instr::Call(argc));
        Ok(res)
    }

    fn compile_call_parts(&mut self, node: Node) -> Result<(usize, ExprVal), String> {
        let callee = node
            .child_by_field_name("function")
            .ok_or_else(|| self.err_node(node, "invalid call expression"))?;
        let args_node = node
            .child_by_field_name("arguments")
            .ok_or_else(|| self.err_node(node, "invalid call expression"))?;
        if callee.kind() == "identifier" {
            let name = self.text(callee).to_string();
            let shadowed = self.lookup(&name).is_some();
            if (name == "make" || name == "new") && !shadowed {
                return self.compile_make_new(node, &name, args_node);
            }
            if self.is_predeclared_function(&name) && !shadowed {
                return self.compile_builtin_call(node, &name, args_node);
            }
        }
        if callee.kind() == "selector_expression" {
            let path = self
                .selector_path(callee)
                .ok_or_else(|| self.err_node(callee, "unsupported method call"))?;
            self.emit(Instr::Load(path.clone()));
            let arg_nodes = self.call_arg_nodes(args_node)?;
            let mut argc = 0usize;
            for arg in arg_nodes {
                argc += self.compile_expanded_arg(arg, None)?;
            }
            let method = path.rsplit('.').next().unwrap_or("");
            let res = if matches!(method, "Print" | "Println" | "Printf") {
                ExprVal::void()
            } else if matches!(method, "Sprintf" | "Sprintln" | "Sprint") {
                ExprVal::single(Ty::Basic("string".to_string()))
            } else {
                ExprVal::single(Ty::Unknown)
            };
            return Ok((argc, res));
        }
        let callee_val = self.compile_expr(callee)?;
        if callee_val.count != 1 {
            self.ensure_single(callee, &callee_val)?;
        }
        let sig_opt = match &callee_val.ty {
            Ty::Func(sig) => Some((**sig).clone()),
            _ => None,
        };
        let arg_nodes = self.call_arg_nodes(args_node)?;
        let mut argc = 0usize;
        let mut arg_index = 0usize;
        for arg in arg_nodes {
            let expected = sig_opt
                .as_ref()
                .and_then(|sig| sig.params.get(arg_index).cloned());
            let ev = self.compile_expr_expect(arg, expected.as_ref())?;
            if ev.count == 0 {
                self.ensure_single(arg, &ev)?;
            }
            if ev.count > 1 {
                let temps: Vec<String> = (0..ev.count)
                    .map(|_| self.fresh_temp("callarg"))
                    .collect();
                self.emit(Instr::Bind(temps.clone(), true));
                for t in &temps {
                    self.emit(Instr::Load(t.clone()));
                }
                argc += ev.count;
                arg_index += ev.count;
            } else {
                argc += 1;
                arg_index += 1;
            }
        }
        if let Some(sig) = &sig_opt {
            if argc > sig.params.len() {
                return Err(self.err_line(
                    self.line(node),
                    format!("too many arguments in call to {}", self.text(callee)),
                ));
            }
            if argc < sig.params.len() {
                return Err(self.err_line(
                    self.line(node),
                    format!("not enough arguments in call to {}", self.text(callee)),
                ));
            }
            let count = sig.results.len();
            if count == 0 {
                return Ok((argc, ExprVal::void()));
            }
            if count == 1 {
                return Ok((argc, ExprVal::single(sig.results[0].clone())));
            }
            return Ok((
                argc,
                ExprVal {
                    ty: sig.results[0].clone(),
                    count,
                    result_types: sig.results.clone(),
                },
            ));
        }
        Ok((argc, ExprVal::single(Ty::Unknown)))
    }

    fn compile_expanded_arg(&mut self, arg: Node, expected: Option<&Ty>) -> Result<usize, String> {
        let ev = self.compile_expr_expect(arg, expected)?;
        if ev.count == 0 {
            self.ensure_single(arg, &ev)?;
        }
        if ev.count > 1 {
            let temps: Vec<String> = (0..ev.count)
                .map(|_| self.fresh_temp("callarg"))
                .collect();
            self.emit(Instr::Bind(temps.clone(), true));
            for t in &temps {
                self.emit(Instr::Load(t.clone()));
            }
            Ok(ev.count)
        } else {
            Ok(1)
        }
    }

    fn compile_make_new(
        &mut self,
        node: Node,
        name: &str,
        args_node: Node,
    ) -> Result<(usize, ExprVal), String> {
        let children = self.call_arg_nodes(args_node)?;
        let type_node = children
            .first()
            .copied()
            .ok_or_else(|| self.err_node(node, format!("{} requires a type argument", name)))?;
        let ty = self.parse_type(type_node)?;
        self.emit(Instr::Load(name.to_string()));
        self.emit(Instr::Push(Literal::Str(ty.source())));
        let mut argc = 1usize;
        for arg in children.iter().skip(1) {
            let ev = self.compile_expr(*arg)?;
            self.ensure_single(*arg, &ev)?;
            argc += 1;
        }
        let result_ty = if name == "new" {
            Ty::Pointer(Box::new(ty))
        } else {
            ty
        };
        Ok((argc, ExprVal::single(result_ty)))
    }

    fn compile_builtin_call(
        &mut self,
        node: Node,
        name: &str,
        args_node: Node,
    ) -> Result<(usize, ExprVal), String> {
        if is_basic_type(name) {
            let args = self.call_arg_nodes(args_node)?;
            if args.len() != 1 {
                return Err(self.err_line(
                    self.line(node),
                    format!("{} conversion requires one argument", name),
                ));
            }
            self.emit(Instr::Load(name.to_string()));
            let ev = self.compile_expr(args[0])?;
            self.ensure_single(args[0], &ev)?;
            return Ok((1, ExprVal::single(Ty::Basic(name.to_string()))));
        }
        let args = self.call_arg_nodes(args_node)?;
        self.emit(Instr::Load(name.to_string()));
        match name {
            "len" | "cap" => {
                if args.len() != 1 {
                    return Err(self.err_line(
                        self.line(node),
                        format!("not enough arguments in call to {}", name),
                    ));
                }
                let ev = self.compile_expr(args[0])?;
                self.ensure_single(args[0], &ev)?;
                Ok((1, ExprVal::single(Ty::Basic("int".to_string()))))
            }
            "append" => {
                if args.is_empty() {
                    return Err(self.err_line(
                        self.line(node),
                        "not enough arguments in call to append",
                    ));
                }
                let first_ev = self.compile_expr(args[0])?;
                self.ensure_single(args[0], &first_ev)?;
                let mut argc = 1usize;
                for arg in args.iter().skip(1) {
                    let ev = self.compile_expr(*arg)?;
                    self.ensure_single(*arg, &ev)?;
                    argc += 1;
                }
                let ret_ty = first_ev.ty;
                Ok((argc, ExprVal::single(ret_ty)))
            }
            "copy" => {
                if args.len() != 2 {
                    return Err(self.err_line(
                        self.line(node),
                        format!("not enough arguments in call to copy"),
                    ));
                }
                for arg in &args {
                    let ev = self.compile_expr(*arg)?;
                    self.ensure_single(*arg, &ev)?;
                }
                Ok((2, ExprVal::single(Ty::Basic("int".to_string()))))
            }
            "println" | "print" | "panic" | "delete" | "close" => {
                let mut argc = 0usize;
                for arg in &args {
                    argc += self.compile_expanded_arg(*arg, None)?;
                }
                Ok((argc, ExprVal::void()))
            }
            "recover" => {
                let mut argc = 0usize;
                for arg in &args {
                    argc += self.compile_expanded_arg(*arg, None)?;
                }
                Ok((argc, ExprVal::single(Ty::Unknown)))
            }
            _ => {
                let mut argc = 0usize;
                for arg in &args {
                    argc += self.compile_expanded_arg(*arg, None)?;
                }
                Ok((argc, ExprVal::single(Ty::Unknown)))
            }
        }
    }

    fn compile_func_literal_expr(&mut self, node: Node) -> Result<ExprVal, String> {
        let sig = self.parse_signature(node)?;
        let param_tys: Vec<Ty> = sig.params.iter().map(|p| p.ty.clone()).collect();
        let result_tys: Vec<Ty> = sig.results.iter().map(|r| r.1.clone()).collect();
        let func = self.compile_function_body(node, "<closure>", &sig)?;
        self.emit(Instr::Closure(func));
        Ok(ExprVal::single(Ty::Func(Box::new(FuncSig {
            params: param_tys,
            results: result_tys,
        }))))
    }

    fn compile_var_decl(&mut self, decl: Node, global: bool) -> Result<(), String> {
        for spec in self.decl_specs(decl) {
            let names_nodes = field_children(spec, "name");
            if names_nodes.is_empty() {
                return Err(self.err_node(spec, "missing variable name"));
            }
            let names: Vec<String> = names_nodes
                .iter()
                .map(|n| self.text(*n).to_string())
                .collect();
            let mut seen_spec: HashMap<String, ()> = HashMap::new();
            for name_node in &names_nodes {
                let name = self.text(*name_node);
                if name == "_" {
                    continue;
                }
                if seen_spec.contains_key(name) {
                    return Err(self.err_node(
                        *name_node,
                        format!("{} redeclared in this block", name),
                    ));
                }
                seen_spec.insert(name.to_string(), ());
                if !global {
                    let exists = self
                        .scopes
                        .last()
                        .is_some_and(|s| s.vars.contains_key(name));
                    if exists {
                        return Err(self.err_node(
                            *name_node,
                            format!("{} redeclared in this block", name),
                        ));
                    }
                }
            }
            let type_node = spec.child_by_field_name("type");
            let value_node = spec.child_by_field_name("value");
            let declared_ty = match type_node {
                Some(t) => Some(self.parse_type(t)?),
                None => None,
            };
            if value_node.is_none() {
                let ty = declared_ty
                    .clone()
                    .ok_or_else(|| self.err_node(spec, "missing type or initialization value"))?;
                let ty_src = ty.source();
                for _ in &names_nodes {
                    self.emit(Instr::Zero(ty_src.clone()));
                }
                self.emit(Instr::Bind(names.clone(), true));
                for (name_node, name) in names_nodes.iter().zip(names.iter()) {
                    if name == "_" {
                        continue;
                    }
                    let sym = Symbol {
                        runtime_name: name.clone(),
                        ty: ty.clone(),
                        kind: SymKind::Var,
                        cval: None,
                    };
                    if global {
                        self.declare_global_symbol(name, sym, self.line(*name_node))?;
                    } else {
                        self.declare_symbol(name, sym, self.line(*name_node))?;
                    }
                }
                continue;
            }
            let value_node = value_node.unwrap();
            let exprs = named_children(value_node);
            let target_tys: Vec<Option<Ty>> = match &declared_ty {
                Some(ty) => vec![Some(ty.clone()); names.len()],
                None => vec![None; names.len()],
            };
            let shape = self.compile_rhs(&exprs, &target_tys, names.len(), spec)?;
            let inferred = shape.types();
            self.emit(Instr::Bind(names.clone(), true));
            for (idx, (name_node, name)) in names_nodes.iter().zip(names.iter()).enumerate() {
                if name == "_" {
                    continue;
                }
                let ty = declared_ty
                    .clone()
                    .unwrap_or_else(|| inferred.get(idx).cloned().unwrap_or(Ty::Unknown));
                let sym = Symbol {
                    runtime_name: name.clone(),
                    ty,
                    kind: SymKind::Var,
                    cval: None,
                };
                if global {
                    self.declare_global_symbol(name, sym, self.line(*name_node))?;
                } else {
                    self.declare_symbol(name, sym, self.line(*name_node))?;
                }
            }
        }
        Ok(())
    }

    fn compile_rhs(
        &mut self,
        exprs: &[Node],
        target_tys: &[Option<Ty>],
        target_count: usize,
        ctx_node: Node,
    ) -> Result<RhsShape, String> {
        if exprs.is_empty() {
            return Err(self.err_node(
                ctx_node,
                format!("assignment mismatch: {} variables but 0 values", target_count),
            ));
        }
        if exprs.len() == 1 {
            let expr = exprs[0];
            let expected = if target_count == 1 {
                target_tys.get(0).and_then(|t| t.as_ref())
            } else {
                None
            };
            let ev = self.compile_expr_expect(expr, expected)?;
            if ev.count == 0 {
                self.ensure_single(expr, &ev)?;
                return Err(self.err_node(expr, "no value used as value"));
            }
            if ev.count > 1 {
                if target_count == 1 {
                    return Err(self.err_node(
                        expr,
                        format!("multiple-value {} in single-value context", self.text(expr)),
                    ));
                }
                if ev.count != target_count {
                    return Err(self.err_node(
                        ctx_node,
                        format!(
                            "assignment mismatch: {} variables but {} values",
                            target_count, ev.count
                        ),
                    ));
                }
                let types = if ev.result_types.len() == ev.count {
                    ev.result_types.clone()
                } else {
                    vec![ev.ty.clone(); ev.count]
                };
                return Ok(RhsShape::Tuple { types });
            }
            if target_count != 1 {
                return Err(self.err_node(
                    ctx_node,
                    format!("assignment mismatch: {} variables but 1 value", target_count),
                ));
            }
            return Ok(RhsShape::Values { types: vec![ev.ty] });
        }
        if exprs.len() != target_count {
            return Err(self.err_node(
                ctx_node,
                format!(
                    "assignment mismatch: {} variables but {} values",
                    target_count,
                    exprs.len()
                ),
            ));
        }
        let mut types = Vec::new();
        for (idx, expr) in exprs.iter().enumerate() {
            let expected = target_tys.get(idx).and_then(|t| t.as_ref());
            let ev = self.compile_expr_expect(*expr, expected)?;
            if ev.count != 1 {
                self.ensure_single(*expr, &ev)?;
                return Err(self.err_node(*expr, "no value used as value"));
            }
            types.push(ev.ty);
        }
        Ok(RhsShape::Values { types })
    }

    fn compile_short_var_decl(&mut self, node: Node) -> Result<(), String> {
        let left_list = node
            .child_by_field_name("left")
            .ok_or_else(|| self.err_node(node, "invalid short variable declaration"))?;
        let right_list = node
            .child_by_field_name("right")
            .ok_or_else(|| self.err_node(node, "invalid short variable declaration"))?;
        let left_nodes = named_children(left_list);
        let exprs = named_children(right_list);
        let mut names = Vec::new();
        for left in &left_nodes {
            if left.kind() != "identifier" {
                return Err(self.err_node(
                    *left,
                    "non-name on left side of :=",
                ));
            }
            names.push(self.text(*left).to_string());
        }
        let mut seen: HashMap<String, ()> = HashMap::new();
        for left in &left_nodes {
            let name = self.text(*left);
            if name == "_" {
                continue;
            }
            if seen.contains_key(name) {
                return Err(self.err_node(
                    *left,
                    format!("{} repeated on left side of :=", name),
                ));
            }
            seen.insert(name.to_string(), ());
        }
        let mut new_count = 0usize;
        for name in &names {
            if name == "_" {
                continue;
            }
            let in_current = self
                .scopes
                .last()
                .is_some_and(|s| s.vars.contains_key(name));
            if !in_current {
                new_count += 1;
            }
        }
        if new_count == 0 {
            return Err(self.err_node(node, "no new variables on left side of :="));
        }
        let mut target_tys: Vec<Option<Ty>> = Vec::new();
        for name in &names {
            if name == "_" {
                target_tys.push(None);
            } else {
                let existing = self
                    .scopes
                    .last()
                    .and_then(|s| s.vars.get(name))
                    .cloned();
                match existing {
                    Some(sym) if sym.kind == SymKind::Var => target_tys.push(Some(sym.ty)),
                    Some(_) => {
                        return Err(self.err_node(
                            node,
                            format!("cannot assign to {}", name),
                        ));
                    }
                    None => target_tys.push(None),
                }
            }
        }
        let shape = self.compile_rhs(&exprs, &target_tys, names.len(), node)?;
        let types = shape.types();
        for (idx, name) in names.iter().enumerate() {
            if name == "_" {
                continue;
            }
            let existing = self
                .scopes
                .last()
                .and_then(|s| s.vars.get(name))
                .cloned();
            if existing.is_none() {
                let ty = types.get(idx).cloned().unwrap_or(Ty::Unknown);
                self.current_scope().vars.insert(
                    name.clone(),
                    Symbol {
                        runtime_name: name.clone(),
                        ty,
                        kind: SymKind::Var,
                        cval: None,
                    },
                );
            }
        }
        self.emit(Instr::Bind(names, true));
        Ok(())
    }
}

enum RhsShape {
    Tuple { types: Vec<Ty> },
    Values { types: Vec<Ty> },
}

impl RhsShape {
    fn types(&self) -> Vec<Ty> {
        match self {
            RhsShape::Tuple { types } | RhsShape::Values { types } => types.clone(),
        }
    }
}

fn index_elem_ty(ty: &Ty) -> Option<Ty> {
    match ty {
        Ty::Slice(elem) | Ty::Array(_, elem) | Ty::Pointer(elem) => Some((**elem).clone()),
        _ => None,
    }
}

#[derive(Clone)]
enum SimpTarget<'t> {
    Blank,
    Ident { runtime_name: String, ty: Ty },
    Index { base: Node<'t>, index: Node<'t> },
}

#[derive(Clone)]
enum StoreTarget {
    Blank,
    Ident { runtime_name: String },
    Index { base_name: String, idx_tmp: String },
}

impl<'s> Compiler<'s> {
    fn compile_stmt(&mut self, node: Node) -> Result<(), String> {
        match node.kind() {
            "labeled_statement" => self.compile_labeled(node),
            "block" => self.compile_block_enter(node),
            "empty_statement" | "comment" => Ok(()),
            "const_declaration" => self.compile_const_decl(node, false),
            "var_declaration" => self.compile_var_decl(node, false),
            "type_declaration" => {
                Err(self.err_node(node, "unsupported local type declaration"))
            }
            "expression_statement" => {
                let expr = node
                    .named_child(0)
                    .ok_or_else(|| self.err_node(node, "empty expression statement"))?;
                let ev = self.compile_expr(expr)?;
                let _ = ev;
                self.emit(Instr::Drop);
                Ok(())
            }
            "assignment_statement" => self.compile_assignment(node),
            "short_var_declaration" => self.compile_short_var_decl(node),
            "inc_statement" => self.compile_inc_dec(node, true),
            "dec_statement" => self.compile_inc_dec(node, false),
            "return_statement" => self.compile_return(node),
            "defer_statement" => self.compile_defer(node),
            "go_statement" => Err(self.err_node(node, "unsupported go statement")),
            "send_statement" => Err(self.err_node(node, "unsupported channel send")),
            "if_statement" => self.compile_if(node),
            "for_statement" => self.compile_for(node, None),
            "expression_switch_statement" => self.compile_switch(node, None),
            "type_switch_statement" => Err(self.err_node(node, "unsupported type switch")),
            "select_statement" => Err(self.err_node(node, "unsupported select statement")),
            "fallthrough_statement" => {
                Err(self.err_node(node, "fallthrough statement out of place"))
            }
            "break_statement" => self.compile_break_continue(node, true),
            "continue_statement" => self.compile_break_continue(node, false),
            "goto_statement" => Err(self.err_node(node, "unsupported goto statement")),
            _ => Err(self.err_node(
                node,
                format!("unsupported statement ({})", node.kind()),
            )),
        }
    }

    fn compile_block_contents(&mut self, block: Node) -> Result<(), String> {
        let stmts = self.collect_stmts(block);
        for stmt in stmts {
            self.compile_stmt(stmt)?;
        }
        Ok(())
    }

    fn compile_block_enter(&mut self, block: Node) -> Result<(), String> {
        self.enter_scope();
        let res = self.compile_block_contents(block);
        self.leave_scope();
        res
    }

    fn compile_labeled(&mut self, node: Node) -> Result<(), String> {
        let label_node = node
            .child_by_field_name("label")
            .ok_or_else(|| self.err_node(node, "invalid labeled statement"))?;
        let label = self.text(label_node).to_string();
        let stmt = named_children(node)
            .into_iter()
            .find(|n| n.id() != label_node.id() && n.kind() != "comment");
        let stmt = match stmt {
            Some(s) => s,
            None => return Err(self.err_node(node, format!("unsupported label {}", label))),
        };
        match stmt.kind() {
            "for_statement" => self.compile_for(stmt, Some(label)),
            "expression_switch_statement" => self.compile_switch(stmt, Some(label)),
            _ => Err(self.err_node(
                node,
                format!("unsupported label on {}", stmt.kind()),
            )),
        }
    }

    fn expression_list_nodes<'t>(&self, node: Node<'t>) -> Vec<Node<'t>> {
        named_children(node)
    }

    fn compile_assignment(&mut self, node: Node) -> Result<(), String> {
        let left_list = node
            .child_by_field_name("left")
            .ok_or_else(|| self.err_node(node, "invalid assignment"))?;
        let right_list = node
            .child_by_field_name("right")
            .ok_or_else(|| self.err_node(node, "invalid assignment"))?;
        let left_nodes = self.expression_list_nodes(left_list);
        let exprs = self.expression_list_nodes(right_list);
        let op = node
            .child_by_field_name("operator")
            .map(|n| self.text(n).to_string())
            .unwrap_or_else(|| "=".to_string());
        if op != "=" {
            return self.compile_compound_assignment(node, &op, &left_nodes, &exprs);
        }
        let mut simple_targets: Vec<SimpTarget> = Vec::new();
        for left in &left_nodes {
            match left.kind() {
                "identifier" => {
                    let name = self.text(*left);
                    if name == "_" {
                        simple_targets.push(SimpTarget::Blank);
                    } else {
                        match self.lookup(name) {
                            Some(sym) => {
                                if sym.kind != SymKind::Var {
                                    return Err(self.err_node(
                                        *left,
                                        format!("cannot assign to {}", name),
                                    ));
                                }
                                simple_targets.push(SimpTarget::Ident {
                                    runtime_name: sym.runtime_name,
                                    ty: sym.ty,
                                });
                            }
                            None => {
                                return Err(self.err_node(
                                    *left,
                                    format!("undefined: {}", name),
                                ));
                            }
                        }
                    }
                }
                "index_expression" => {
                    let base = left
                        .child_by_field_name("operand")
                        .ok_or_else(|| self.err_node(*left, "invalid assignment target"))?;
                    let index = left
                        .child_by_field_name("index")
                        .ok_or_else(|| self.err_node(*left, "invalid assignment target"))?;
                    simple_targets.push(SimpTarget::Index { base, index });
                }
                _ => {
                    return Err(self.err_node(
                        *left,
                        format!("cannot assign to {}", self.text(*left)),
                    ));
                }
            }
        }
        let all_ident = simple_targets
            .iter()
            .all(|t| matches!(t, SimpTarget::Blank | SimpTarget::Ident { .. }));
        if all_ident {
            let mut names = Vec::new();
            let mut target_tys = Vec::new();
            for t in &simple_targets {
                match t {
                    SimpTarget::Blank => {
                        names.push("_".to_string());
                        target_tys.push(None);
                    }
                    SimpTarget::Ident { runtime_name, ty } => {
                        names.push(runtime_name.clone());
                        target_tys.push(Some(ty.clone()));
                    }
                    SimpTarget::Index { .. } => unreachable!(),
                }
            }
            let _shape = self.compile_rhs(&exprs, &target_tys, names.len(), node)?;
            self.emit(Instr::Bind(names, false));
            return Ok(());
        }
        if simple_targets.len() == 1 && exprs.len() == 1 {
            if let SimpTarget::Index { base, index } = &simple_targets[0] {
                let base = *base;
                let index = *index;
                let base_ev = self.compile_expr(base)?;
                self.ensure_single(base, &base_ev)?;
                let idx_ev = self.compile_expr(index)?;
                self.ensure_single(index, &idx_ev)?;
                let elem_ty = index_elem_ty(&base_ev.ty);
                let val_ev = self.compile_expr_expect(exprs[0], elem_ty.as_ref())?;
                self.ensure_single(exprs[0], &val_ev)?;
                self.emit(Instr::StoreIndex);
                self.emit(Instr::Drop);
                return Ok(());
            }
        }
        // General simultaneous assignment with index targets and/or mixed
        // targets: evaluate LHS address operands, then RHS values, then store.
        let mut store_targets: Vec<StoreTarget> = Vec::new();
        let mut target_tys: Vec<Option<Ty>> = Vec::new();
        for t in &simple_targets {
            match t {
                SimpTarget::Blank => {
                    store_targets.push(StoreTarget::Blank);
                    target_tys.push(None);
                }
                SimpTarget::Ident { runtime_name, ty } => {
                    store_targets.push(StoreTarget::Ident {
                        runtime_name: runtime_name.clone(),
                    });
                    target_tys.push(Some(ty.clone()));
                }
                SimpTarget::Index { base, index } => {
                    let base = *base;
                    let index = *index;
                    let (base_ty, base_name) = self.prepare_index_base(base, "base")?;
                    let idx_ev = self.compile_expr(index)?;
                    self.ensure_single(index, &idx_ev)?;
                    let idx_tmp = self.fresh_temp("idx");
                    self.emit(Instr::Bind(vec![idx_tmp.clone()], true));
                    let elem_ty = index_elem_ty(&base_ty);
                    target_tys.push(elem_ty);
                    store_targets.push(StoreTarget::Index { base_name, idx_tmp });
                }
            }
        }
        let _shape = self.compile_rhs(&exprs, &target_tys, store_targets.len(), node)?;
        let val_temps: Vec<String> = (0..store_targets.len())
            .map(|_| self.fresh_temp("asgnval"))
            .collect();
        self.emit(Instr::Bind(val_temps.clone(), true));
        for (target, val_tmp) in store_targets.iter().zip(val_temps.iter()) {
            match target {
                StoreTarget::Blank => {}
                StoreTarget::Ident { runtime_name } => {
                    self.emit(Instr::Load(val_tmp.clone()));
                    self.emit(Instr::Bind(vec![runtime_name.clone()], false));
                }
                StoreTarget::Index { base_name, idx_tmp } => {
                    self.emit(Instr::Load(base_name.clone()));
                    self.emit(Instr::Load(idx_tmp.clone()));
                    self.emit(Instr::Load(val_tmp.clone()));
                    self.emit(Instr::StoreIndex);
                    self.emit(Instr::Drop);
                }
            }
        }
        Ok(())
    }

    fn direct_indexable_var(&self, node: Node) -> Option<(String, Ty)> {
        let mut node = node;
        while node.kind() == "parenthesized_expression" {
            node = node.named_child(0)?;
        }
        if node.kind() != "identifier" {
            return None;
        }
        let name = self.text(node);
        let sym = self.lookup(name)?;
        if sym.kind != SymKind::Var {
            return None;
        }
        if matches!(sym.ty, Ty::Array(..)) {
            Some((sym.runtime_name, sym.ty))
        } else {
            None
        }
    }

    fn prepare_index_base(&mut self, base: Node, temp_prefix: &str) -> Result<(Ty, String), String> {
        if let Some((runtime_name, ty)) = self.direct_indexable_var(base) {
            return Ok((ty, runtime_name));
        }
        let base_ev = self.compile_expr(base)?;
        self.ensure_single(base, &base_ev)?;
        let base_tmp = self.fresh_temp(temp_prefix);
        self.emit(Instr::Bind(vec![base_tmp.clone()], true));
        Ok((base_ev.ty, base_tmp))
    }

    fn compile_compound_assignment(
        &mut self,
        node: Node,
        op: &str,
        left_nodes: &[Node],
        exprs: &[Node],
    ) -> Result<(), String> {
        if left_nodes.len() != 1 || exprs.len() != 1 {
            return Err(self.err_node(node, "assignment mismatch in compound assignment"));
        }
        let base_op = op.trim_end_matches('=').to_string();
        let target = left_nodes[0];
        let rhs = exprs[0];
        match target.kind() {
            "identifier" => {
                let name = self.text(target);
                if name == "_" {
                    return Err(self.err_node(target, "cannot assign to _"));
                }
                let sym = match self.lookup(name) {
                    Some(s) => s,
                    None => {
                        return Err(self.err_node(target, format!("undefined: {}", name)));
                    }
                };
                if sym.kind != SymKind::Var {
                    return Err(self.err_node(target, format!("cannot assign to {}", name)));
                }
                self.emit(Instr::Load(sym.runtime_name.clone()));
                let ev = self.compile_expr_expect(rhs, Some(&sym.ty))?;
                self.ensure_single(rhs, &ev)?;
                self.emit(Instr::Binary(base_op));
                self.emit(Instr::Bind(vec![sym.runtime_name], false));
                Ok(())
            }
            "index_expression" => {
                let base = target
                    .child_by_field_name("operand")
                    .ok_or_else(|| self.err_node(target, "invalid assignment target"))?;
                let index = target
                    .child_by_field_name("index")
                    .ok_or_else(|| self.err_node(target, "invalid assignment target"))?;
                let (base_ty, base_name) = self.prepare_index_base(base, "cbase")?;
                let idx_ev = self.compile_expr(index)?;
                self.ensure_single(index, &idx_ev)?;
                let idx_tmp = self.fresh_temp("cidx");
                self.emit(Instr::Bind(vec![idx_tmp.clone()], true));
                self.emit(Instr::Load(base_name.clone()));
                self.emit(Instr::Load(idx_tmp.clone()));
                self.emit(Instr::Index);
                let elem_ty = index_elem_ty(&base_ty);
                let ev = self.compile_expr_expect(rhs, elem_ty.as_ref())?;
                self.ensure_single(rhs, &ev)?;
                self.emit(Instr::Binary(base_op));
                let val_tmp = self.fresh_temp("cval");
                self.emit(Instr::Bind(vec![val_tmp.clone()], true));
                self.emit(Instr::Load(base_name));
                self.emit(Instr::Load(idx_tmp));
                self.emit(Instr::Load(val_tmp));
                self.emit(Instr::StoreIndex);
                self.emit(Instr::Drop);
                Ok(())
            }
            _ => Err(self.err_node(target, format!("cannot assign to {}", self.text(target)))),
        }
    }

    fn compile_inc_dec(&mut self, node: Node, is_inc: bool) -> Result<(), String> {
        let target = node
            .named_child(0)
            .ok_or_else(|| self.err_node(node, "invalid increment statement"))?;
        let op = if is_inc { "+" } else { "-" };
        match target.kind() {
            "identifier" => {
                let name = self.text(target);
                let sym = match self.lookup(name) {
                    Some(s) => s,
                    None => {
                        return Err(self.err_node(target, format!("undefined: {}", name)));
                    }
                };
                if sym.kind != SymKind::Var {
                    return Err(self.err_node(target, format!("cannot assign to {}", name)));
                }
                self.emit(Instr::Load(sym.runtime_name.clone()));
                if sym.ty.is_float() {
                    self.emit(Instr::Push(Literal::Float(1.0)));
                } else {
                    self.emit(Instr::Push(Literal::Int(1)));
                }
                self.emit(Instr::Binary(op.to_string()));
                self.emit(Instr::Bind(vec![sym.runtime_name], false));
                Ok(())
            }
            "index_expression" => {
                let base = target
                    .child_by_field_name("operand")
                    .ok_or_else(|| self.err_node(target, "invalid increment target"))?;
                let index = target
                    .child_by_field_name("index")
                    .ok_or_else(|| self.err_node(target, "invalid increment target"))?;
                let (base_ty, base_name) = self.prepare_index_base(base, "ibase")?;
                let idx_ev = self.compile_expr(index)?;
                self.ensure_single(index, &idx_ev)?;
                let idx_tmp = self.fresh_temp("iidx");
                self.emit(Instr::Bind(vec![idx_tmp.clone()], true));
                self.emit(Instr::Load(base_name.clone()));
                self.emit(Instr::Load(idx_tmp.clone()));
                self.emit(Instr::Index);
                let elem_ty = index_elem_ty(&base_ty);
                if elem_ty.as_ref().is_some_and(Ty::is_float) {
                    self.emit(Instr::Push(Literal::Float(1.0)));
                } else {
                    self.emit(Instr::Push(Literal::Int(1)));
                }
                self.emit(Instr::Binary(op.to_string()));
                let val_tmp = self.fresh_temp("ival");
                self.emit(Instr::Bind(vec![val_tmp.clone()], true));
                self.emit(Instr::Load(base_name));
                self.emit(Instr::Load(idx_tmp));
                self.emit(Instr::Load(val_tmp));
                self.emit(Instr::StoreIndex);
                self.emit(Instr::Drop);
                Ok(())
            }
            _ => Err(self.err_node(target, "invalid increment target")),
        }
    }

    fn compile_return(&mut self, node: Node) -> Result<(), String> {
        let results = self.fn_results.clone();
        let expr_list = named_children(node)
            .into_iter()
            .find(|n| n.kind() == "expression_list");
        let exprs = match expr_list {
            Some(list) => named_children(list),
            None => Vec::new(),
        };
        if exprs.is_empty() {
            if results.is_empty() {
                self.emit(Instr::Return(0));
                return Ok(());
            }
            let all_named = results
                .iter()
                .all(|(name, _)| !name.is_empty() && name != "_");
            if all_named {
                self.emit(Instr::Return(0));
                return Ok(());
            }
            return Err(self.err_node(node, "not enough return values"));
        }
        if results.is_empty() {
            return Err(self.err_node(node, "too many return values"));
        }
        if exprs.len() == 1 {
            let expr = exprs[0];
            let expected = if results.len() == 1 {
                Some(&results[0].1)
            } else {
                None
            };
            let ev = self.compile_expr_expect(expr, expected)?;
            if ev.count == 0 {
                self.ensure_single(expr, &ev)?;
                return Err(self.err_node(node, "not enough return values"));
            }
            if ev.count > 1 {
                if ev.count > results.len() {
                    return Err(self.err_node(node, "too many return values"));
                }
                if ev.count < results.len() {
                    return Err(self.err_node(node, "not enough return values"));
                }
                let temps: Vec<String> = (0..ev.count)
                    .map(|_| self.fresh_temp("ret"))
                    .collect();
                self.emit(Instr::Bind(temps.clone(), true));
                for t in &temps {
                    self.emit(Instr::Load(t.clone()));
                }
                self.emit(Instr::Return(ev.count));
                return Ok(());
            }
            if results.len() > 1 {
                return Err(self.err_node(node, "not enough return values"));
            }
            self.emit(Instr::Return(1));
            return Ok(());
        }
        if exprs.len() > results.len() {
            return Err(self.err_node(node, "too many return values"));
        }
        if exprs.len() < results.len() {
            return Err(self.err_node(node, "not enough return values"));
        }
        for (idx, expr) in exprs.iter().enumerate() {
            let expected = Some(&results[idx].1);
            let ev = self.compile_expr_expect(*expr, expected)?;
            self.ensure_single(*expr, &ev)?;
        }
        self.emit(Instr::Return(exprs.len()));
        Ok(())
    }

    fn compile_defer(&mut self, node: Node) -> Result<(), String> {
        let expr = node
            .named_child(0)
            .ok_or_else(|| self.err_node(node, "invalid defer statement"))?;
        if expr.kind() != "call_expression" {
            return Err(self.err_node(node, "defer requires a function call"));
        }
        let (argc, _res) = self.compile_call_parts(expr)?;
        self.emit(Instr::Defer(argc));
        Ok(())
    }

    fn compile_if(&mut self, node: Node) -> Result<(), String> {
        self.enter_scope();
        if let Some(init) = node.child_by_field_name("initializer") {
            self.compile_stmt(init)?;
        }
        let cond = node
            .child_by_field_name("condition")
            .ok_or_else(|| self.err_node(node, "invalid if condition"))?;
        let cond_ev = self.compile_expr(cond)?;
        self.ensure_single(cond, &cond_ev)?;
        let jf = self.emit_jump_false_placeholder();
        let cons = node
            .child_by_field_name("consequence")
            .ok_or_else(|| self.err_node(node, "invalid if statement"))?;
        self.compile_block_enter(cons)?;
        let alt = node.child_by_field_name("alternative");
        if let Some(alt_node) = alt {
            let j_end = self.emit_jump_placeholder();
            self.patch_here(jf);
            if alt_node.kind() == "if_statement" {
                self.compile_if(alt_node)?;
            } else {
                self.compile_block_enter(alt_node)?;
            }
            self.patch_here(j_end);
        } else {
            self.patch_here(jf);
        }
        self.leave_scope();
        Ok(())
    }

    fn next_ctrl_id(&mut self) -> usize {
        let id = self.ctrl_id;
        self.ctrl_id += 1;
        id
    }

    fn resolve_control_jumps(&mut self, id: usize, break_label: usize, continue_label: usize) {
        let mut remaining = Vec::new();
        let pending = std::mem::take(&mut self.pending_jumps);
        for p in pending {
            if p.target_id == id {
                let target = if p.is_continue {
                    continue_label
                } else {
                    break_label
                };
                self.patch_jump(p.code_idx, target);
            } else {
                remaining.push(p);
            }
        }
        self.pending_jumps = remaining;
    }

    fn compile_break_continue(&mut self, node: Node, is_break: bool) -> Result<(), String> {
        let label_node = named_children(node)
            .into_iter()
            .find(|n| n.kind() == "label_name");
        let label = label_node.map(|n| self.text(n).to_string());
        let found: Option<(usize, usize, usize)> = if is_break {
            if let Some(lbl) = &label {
                self.control.iter().rev().find_map(|c| match c {
                    Ctl::Loop(l) if l.label.as_deref() == Some(lbl.as_str()) => {
                        Some((l.id, l.break_label, l.break_depth))
                    }
                    Ctl::Switch(s) if s.label.as_deref() == Some(lbl.as_str()) => {
                        Some((s.id, s.break_label, s.break_depth))
                    }
                    _ => None,
                })
            } else {
                self.control.iter().rev().find_map(|c| match c {
                    Ctl::Loop(l) => Some((l.id, l.break_label, l.break_depth)),
                    Ctl::Switch(s) => Some((s.id, s.break_label, s.break_depth)),
                })
            }
        } else if let Some(lbl) = &label {
            self.control.iter().rev().find_map(|c| match c {
                Ctl::Loop(l) if l.label.as_deref() == Some(lbl.as_str()) => {
                    Some((l.id, l.continue_label, l.continue_depth))
                }
                _ => None,
            })
        } else {
            self.control.iter().rev().find_map(|c| match c {
                Ctl::Loop(l) => Some((l.id, l.continue_label, l.continue_depth)),
                _ => None,
            })
        };
        let (id, _label, depth) = match found {
            Some(f) => f,
            None => {
                if is_break {
                    return Err(self.err_node(node, "break is not in a loop"));
                } else {
                    return Err(self.err_node(node, "continue is not in a loop"));
                }
            }
        };
        let leaves = self.scope_depth.saturating_sub(depth);
        self.emit_leaves(leaves);
        let idx = self.emit_jump_placeholder();
        self.pending_jumps.push(PendingJump {
            code_idx: idx,
            target_id: id,
            is_continue: !is_break,
        });
        Ok(())
    }

    fn node_contains_kind(&self, node: Node, kind: &str) -> bool {
        if node.kind() == kind {
            return true;
        }
        for i in 0..node.child_count() {
            if let Some(child) = node.child(i) {
                if self.node_contains_kind(child, kind) {
                    return true;
                }
            }
        }
        false
    }

    fn compile_for(&mut self, node: Node, label: Option<String>) -> Result<(), String> {
        let body = node
            .child_by_field_name("body")
            .ok_or_else(|| self.err_node(node, "invalid for statement"))?;
        let mut clause: Option<Node> = None;
        let mut cond_expr: Option<Node> = None;
        for child in named_children(node) {
            if child.id() == body.id() {
                continue;
            }
            match child.kind() {
                "for_clause" | "range_clause" => clause = Some(child),
                _ => cond_expr = Some(child),
            }
        }
        if let Some(cl) = clause {
            if cl.kind() == "range_clause" {
                return self.compile_range_for(node, cl, body, label);
            }
            return self.compile_for_clause(node, cl, body, label);
        }
        self.compile_condition_for(node, cond_expr, body, label)
    }

    fn compile_condition_for(
        &mut self,
        _node: Node,
        cond_expr: Option<Node>,
        body: Node,
        label: Option<String>,
    ) -> Result<(), String> {
        self.enter_scope();
        let d_loop = self.scope_depth;
        let id = self.next_ctrl_id();
        let ctx = LoopCtx {
            id,
            label,
            break_label: 0,
            break_depth: d_loop,
            continue_label: 0,
            continue_depth: d_loop,
        };
        self.control.push(Ctl::Loop(ctx));
        let start = self.code.len();
        let jf = if let Some(cond) = cond_expr {
            let ev = self.compile_expr(cond)?;
            self.ensure_single(cond, &ev)?;
            Some(self.emit_jump_false_placeholder())
        } else {
            None
        };
        self.compile_block_enter(body)?;
        let continue_label = self.code.len();
        self.emit(Instr::Jump(start));
        let break_label = self.code.len();
        if let Some(j) = jf {
            self.patch_jump(j, break_label);
        }
        self.resolve_control_jumps(id, break_label, continue_label);
        self.control.pop();
        self.leave_scope();
        Ok(())
    }

    fn compile_for_clause(
        &mut self,
        _node: Node,
        clause: Node,
        body: Node,
        label: Option<String>,
    ) -> Result<(), String> {
        let init = clause.child_by_field_name("initializer");
        let condition = clause.child_by_field_name("condition");
        let update = clause.child_by_field_name("update");
        let body_has_closure = self.node_contains_kind(body, "func_literal");
        let per_iter = body_has_closure
            && init.is_some_and(|n| {
                n.kind() == "short_var_declaration"
                    && named_children(
                        n.child_by_field_name("left").unwrap_or(n),
                    )
                    .iter()
                    .any(|x| x.kind() == "identifier" && self.text(*x) != "_")
            });
        if per_iter {
            return self.compile_for_clause_per_iter(clause, body, label, init.unwrap(), condition, update);
        }
        self.enter_scope();
        let d_loop = self.scope_depth;
        if let Some(init_node) = init {
            self.compile_stmt(init_node)?;
        }
        let id = self.next_ctrl_id();
        let ctx = LoopCtx {
            id,
            label,
            break_label: 0,
            break_depth: d_loop,
            continue_label: 0,
            continue_depth: d_loop,
        };
        self.control.push(Ctl::Loop(ctx));
        let start = self.code.len();
        let jf = if let Some(cond) = condition {
            let ev = self.compile_expr(cond)?;
            self.ensure_single(cond, &ev)?;
            Some(self.emit_jump_false_placeholder())
        } else {
            None
        };
        self.compile_block_enter(body)?;
        let continue_label = self.code.len();
        if let Some(upd) = update {
            self.compile_stmt(upd)?;
        }
        self.emit(Instr::Jump(start));
        let break_label = self.code.len();
        if let Some(j) = jf {
            self.patch_jump(j, break_label);
        }
        self.resolve_control_jumps(id, break_label, continue_label);
        self.control.pop();
        self.leave_scope();
        Ok(())
    }

    fn compile_for_clause_per_iter(
        &mut self,
        _clause: Node,
        body: Node,
        label: Option<String>,
        init: Node,
        condition: Option<Node>,
        update: Option<Node>,
    ) -> Result<(), String> {
        let left_list = init
            .child_by_field_name("left")
            .ok_or_else(|| self.err_node(init, "invalid for initializer"))?;
        let right_list = init
            .child_by_field_name("right")
            .ok_or_else(|| self.err_node(init, "invalid for initializer"))?;
        let left_nodes = named_children(left_list);
        let exprs = named_children(right_list);
        let mut names = Vec::new();
        for l in &left_nodes {
            if l.kind() != "identifier" {
                return Err(self.err_node(*l, "non-name on left side of :="));
            }
            names.push(self.text(*l).to_string());
        }
        let mut seen: HashMap<String, ()> = HashMap::new();
        for (idx, n) in left_nodes.iter().enumerate() {
            let name = &names[idx];
            if name == "_" {
                continue;
            }
            if seen.contains_key(name) {
                return Err(self.err_node(
                    *n,
                    format!("{} repeated on left side of :=", name),
                ));
            }
            seen.insert(name.clone(), ());
        }
        if names.iter().all(|n| n == "_") {
            return Err(self.err_node(init, "no new variables on left side of :="));
        }
        let loop_id = self.fresh_loop_id();
        let hidden_names: Vec<String> = names
            .iter()
            .map(|n| {
                if n == "_" {
                    "_".to_string()
                } else {
                    format!("$loop{}_{}", loop_id, n)
                }
            })
            .collect();
        self.enter_scope();
        let d_loop = self.scope_depth;
        let target_tys = vec![None; names.len()];
        let shape = self.compile_rhs(&exprs, &target_tys, names.len(), init)?;
        let types = shape.types();
        self.emit(Instr::Bind(hidden_names.clone(), true));
        let mut loop_vars: Vec<(String, String, Ty)> = Vec::new();
        for (idx, name) in names.iter().enumerate() {
            if name == "_" {
                continue;
            }
            let ty = types.get(idx).cloned().unwrap_or(Ty::Unknown);
            let hidden = hidden_names[idx].clone();
            self.current_scope().vars.insert(
                name.clone(),
                Symbol {
                    runtime_name: hidden.clone(),
                    ty: ty.clone(),
                    kind: SymKind::Var,
                    cval: None,
                },
            );
            loop_vars.push((name.clone(), hidden, ty));
        }
        let id = self.next_ctrl_id();
        let ctx = LoopCtx {
            id,
            label,
            break_label: 0,
            break_depth: d_loop,
            continue_label: 0,
            continue_depth: d_loop + 1,
        };
        self.control.push(Ctl::Loop(ctx));
        let start = self.code.len();
        let jf = if let Some(cond) = condition {
            let ev = self.compile_expr(cond)?;
            self.ensure_single(cond, &ev)?;
            Some(self.emit_jump_false_placeholder())
        } else {
            None
        };
        self.enter_scope();
        for (name, hidden, ty) in &loop_vars {
            self.emit(Instr::Load(hidden.clone()));
            self.emit(Instr::Bind(vec![name.clone()], true));
            self.current_scope().vars.insert(
                name.clone(),
                Symbol {
                    runtime_name: name.clone(),
                    ty: ty.clone(),
                    kind: SymKind::Var,
                    cval: None,
                },
            );
        }
        self.compile_block_enter(body)?;
        let continue_label = self.code.len();
        for (name, hidden, _) in &loop_vars {
            self.emit(Instr::Load(name.clone()));
            self.emit(Instr::Bind(vec![hidden.clone()], false));
        }
        self.leave_scope();
        if let Some(upd) = update {
            self.compile_stmt(upd)?;
        }
        self.emit(Instr::Jump(start));
        let break_label = self.code.len();
        if let Some(j) = jf {
            self.patch_jump(j, break_label);
        }
        self.resolve_control_jumps(id, break_label, continue_label);
        self.control.pop();
        self.leave_scope();
        Ok(())
    }

    fn compile_range_for(
        &mut self,
        _node: Node,
        clause: Node,
        body: Node,
        label: Option<String>,
    ) -> Result<(), String> {
        let right = clause
            .child_by_field_name("right")
            .ok_or_else(|| self.err_node(clause, "invalid range clause"))?;
        let left_list = clause.child_by_field_name("left");
        let mut names: Vec<String> = Vec::new();
        let mut left_nodes: Vec<Node> = Vec::new();
        if let Some(ll) = left_list {
            left_nodes = named_children(ll);
            for l in &left_nodes {
                if l.kind() != "identifier" {
                    return Err(self.err_node(*l, "range variable must be an identifier"));
                }
                names.push(self.text(*l).to_string());
            }
        }
        if names.len() > 2 {
            return Err(self.err_node(clause, "too many variables in range clause"));
        }
        let declare = if left_list.is_some() {
            all_children(clause).iter().any(|c| c.kind() == ":=")
        } else {
            false
        };
        if declare {
            let mut seen: HashMap<String, ()> = HashMap::new();
            for l in &left_nodes {
                let name = self.text(*l);
                if name == "_" {
                    continue;
                }
                if seen.contains_key(name) {
                    return Err(self.err_node(
                        *l,
                        format!("{} repeated on left side of :=", name),
                    ));
                }
                seen.insert(name.to_string(), ());
            }
        } else if left_list.is_some() {
            for l in &left_nodes {
                let name = self.text(*l);
                if name == "_" {
                    continue;
                }
                match self.lookup(name) {
                    Some(sym) if sym.kind == SymKind::Var => {}
                    Some(_) => {
                        return Err(self.err_node(*l, format!("cannot assign to {}", name)));
                    }
                    None => {
                        return Err(self.err_node(*l, format!("undefined: {}", name)));
                    }
                }
            }
        }
        self.enter_scope();
        let d_loop = self.scope_depth;
        let right_ev = self.compile_expr(right)?;
        self.ensure_single(right, &right_ev)?;
        let iter_tmp = self.fresh_temp("rangeexpr");
        self.emit(Instr::Bind(vec![iter_tmp.clone()], true));
        let idx_tmp = self.fresh_temp("rangeidx");
        self.emit(Instr::Push(Literal::Int(0)));
        self.emit(Instr::Bind(vec![idx_tmp.clone()], true));
        let is_int_range = right_ev.ty.is_integer();
        let second_ty = match &right_ev.ty {
            Ty::Slice(elem) | Ty::Array(_, elem) => (**elem).clone(),
            Ty::Basic(name) if name == "string" => Ty::Basic("int".to_string()),
            _ => Ty::Unknown,
        };
        let id = self.next_ctrl_id();
        let ctx = LoopCtx {
            id,
            label,
            break_label: 0,
            break_depth: d_loop,
            continue_label: 0,
            continue_depth: d_loop + 1,
        };
        self.control.push(Ctl::Loop(ctx));
        let start = self.code.len();
        let jf = if is_int_range {
            self.emit(Instr::Load(idx_tmp.clone()));
            self.emit(Instr::Load(iter_tmp.clone()));
            self.emit(Instr::Binary("<".to_string()));
            self.emit_jump_false_placeholder()
        } else {
            self.emit(Instr::Load(idx_tmp.clone()));
            self.emit(Instr::Load("len".to_string()));
            self.emit(Instr::Load(iter_tmp.clone()));
            self.emit(Instr::Call(1));
            self.emit(Instr::Binary("<".to_string()));
            self.emit_jump_false_placeholder()
        };
        if !is_int_range && names.len() > 2 {
            return Err(self.err_node(clause, "too many variables in range clause"));
        }
        if is_int_range && names.len() > 1 {
            return Err(self.err_node(
                clause,
                "range over integer permits only one iteration variable",
            ));
        }
        self.enter_scope();
        if is_int_range {
            if !names.is_empty() {
                self.emit(Instr::Load(idx_tmp.clone()));
                self.emit(Instr::Bind(names.clone(), declare));
                if declare {
                    if let Some(name) = names.get(0) {
                        if name != "_" {
                            self.current_scope().vars.insert(
                                name.clone(),
                                Symbol {
                                    runtime_name: name.clone(),
                                    ty: Ty::Basic("int".to_string()),
                                    kind: SymKind::Var,
                                    cval: None,
                                },
                            );
                        }
                    }
                }
            }
            self.emit(Instr::Load(idx_tmp.clone()));
            self.emit(Instr::Push(Literal::Int(1)));
            self.emit(Instr::Binary("+".to_string()));
            self.emit(Instr::Bind(vec![idx_tmp.clone()], false));
        } else {
            let val_tmp = self.fresh_temp("rangeval");
            let next_tmp = self.fresh_temp("rangenext");
            self.emit(Instr::Load("$range".to_string()));
            self.emit(Instr::Load(iter_tmp.clone()));
            self.emit(Instr::Load(idx_tmp.clone()));
            self.emit(Instr::Call(2));
            self.emit(Instr::Bind(
                vec![val_tmp.clone(), next_tmp.clone()],
                true,
            ));
            if !names.is_empty() {
                self.emit(Instr::Load(idx_tmp.clone()));
                if names.len() >= 2 {
                    self.emit(Instr::Load(val_tmp.clone()));
                }
                self.emit(Instr::Bind(names.clone(), declare));
                if declare {
                    if let Some(name) = names.get(0) {
                        if name != "_" {
                            self.current_scope().vars.insert(
                                name.clone(),
                                Symbol {
                                    runtime_name: name.clone(),
                                    ty: Ty::Basic("int".to_string()),
                                    kind: SymKind::Var,
                                    cval: None,
                                },
                            );
                        }
                    }
                    if let Some(name) = names.get(1) {
                        if name != "_" {
                            self.current_scope().vars.insert(
                                name.clone(),
                                Symbol {
                                    runtime_name: name.clone(),
                                    ty: second_ty.clone(),
                                    kind: SymKind::Var,
                                    cval: None,
                                },
                            );
                        }
                    }
                }
            }
            self.emit(Instr::Load(next_tmp));
            self.emit(Instr::Bind(vec![idx_tmp.clone()], false));
        }
        self.compile_block_enter(body)?;
        let continue_label = self.code.len();
        self.leave_scope();
        self.emit(Instr::Jump(start));
        let break_label = self.code.len();
        self.patch_jump(jf, break_label);
        self.resolve_control_jumps(id, break_label, continue_label);
        self.control.pop();
        self.leave_scope();
        Ok(())
    }

    fn clause_stmts<'t>(&self, clause: Node<'t>) -> Vec<Node<'t>> {
        for child in named_children(clause) {
            if child.kind() == "statement_list" {
                return self.collect_stmts(child);
            }
        }
        Vec::new()
    }

    fn compile_switch(&mut self, node: Node, label: Option<String>) -> Result<(), String> {
        let init = node.child_by_field_name("initializer");
        let value = node.child_by_field_name("value");
        let mut clauses: Vec<Node> = Vec::new();
        let mut default_idx: Option<usize> = None;
        for child in named_children(node) {
            match child.kind() {
                "expression_case" => clauses.push(child),
                "default_case" => {
                    if default_idx.is_some() {
                        return Err(self.err_node(child, "multiple defaults in switch"));
                    }
                    default_idx = Some(clauses.len());
                    clauses.push(child);
                }
                _ => {}
            }
        }
        self.enter_scope();
        let d_switch = self.scope_depth;
        if let Some(init_node) = init {
            self.compile_stmt(init_node)?;
        }
        let tag_tmp = if let Some(val_node) = value {
            let ev = self.compile_expr(val_node)?;
            self.ensure_single(val_node, &ev)?;
            let tmp = self.fresh_temp("switchtag");
            self.emit(Instr::Bind(vec![tmp.clone()], true));
            Some(tmp)
        } else {
            None
        };
        let id = self.next_ctrl_id();
        let ctx = SwitchCtx {
            id,
            label,
            break_label: 0,
            break_depth: d_switch,
        };
        self.control.push(Ctl::Switch(ctx));
        let mut match_jumps: Vec<(usize, usize)> = Vec::new();
        let mut cleanup_jumps: Vec<usize> = Vec::new();
        let mut fallthrough_jumps: Vec<(usize, usize)> = Vec::new();
        // Dispatch section.
        for (ci, clause) in clauses.iter().enumerate() {
            if clause.kind() != "expression_case" {
                continue;
            }
            let value_list = clause
                .child_by_field_name("value")
                .ok_or_else(|| self.err_node(*clause, "invalid case clause"))?;
            for case_expr in named_children(value_list) {
                if let Some(tag) = &tag_tmp {
                    self.emit(Instr::Load(tag.clone()));
                    let ev = self.compile_expr(case_expr)?;
                    self.ensure_single(case_expr, &ev)?;
                    self.emit(Instr::Binary("==".to_string()));
                } else {
                    let ev = self.compile_expr(case_expr)?;
                    self.ensure_single(case_expr, &ev)?;
                }
                let jf = self.emit_jump_false_placeholder();
                let jbody = self.emit_jump_placeholder();
                match_jumps.push((jbody, ci));
                self.patch_here(jf);
            }
        }
        if let Some(di) = default_idx {
            let jd = self.emit_jump_placeholder();
            match_jumps.push((jd, di));
        } else {
            let jd = self.emit_jump_placeholder();
            cleanup_jumps.push(jd);
        }
        let mut body_labels: Vec<usize> = vec![0; clauses.len()];
        for (ci, clause) in clauses.iter().enumerate() {
            body_labels[ci] = self.code.len();
            self.enter_scope();
            let stmts = self.clause_stmts(*clause);
            let mut fell_through = false;
            for (si, stmt) in stmts.iter().enumerate() {
                if stmt.kind() == "fallthrough_statement" {
                    if ci + 1 >= clauses.len() {
                        return Err(self.err_node(*stmt, "fallthrough statement out of place"));
                    }
                    if self.scope_depth != d_switch + 1 {
                        return Err(self.err_node(*stmt, "fallthrough statement out of place"));
                    }
                    if stmts[si + 1..]
                        .iter()
                        .any(|s| s.kind() != "empty_statement" && s.kind() != "comment")
                    {
                        return Err(self.err_node(*stmt, "fallthrough statement out of place"));
                    }
                    self.emit_leaves(self.scope_depth - d_switch);
                    let jf = self.emit_jump_placeholder();
                    fallthrough_jumps.push((jf, ci + 1));
                    self.scope_depth -= 1;
                    self.pop_scope();
                    fell_through = true;
                    break;
                }
                self.compile_stmt(*stmt)?;
            }
            if !fell_through {
                self.leave_scope();
                let je = self.emit_jump_placeholder();
                cleanup_jumps.push(je);
            }
        }
        let cleanup_label = self.code.len();
        for idx in cleanup_jumps {
            self.patch_jump(idx, cleanup_label);
        }
        for (idx, ci) in match_jumps {
            self.patch_jump(idx, body_labels[ci]);
        }
        for (idx, ci) in fallthrough_jumps {
            self.patch_jump(idx, body_labels[ci]);
        }
        self.resolve_control_jumps(id, cleanup_label, 0);
        self.control.pop();
        self.leave_scope();
        Ok(())
    }

    fn compile_function_decl(&mut self, node: Node, name: &str) -> Result<Function, String> {
        let sig = self.parse_signature(node)?;
        self.compile_function_body(node, name, &sig)
    }

    fn compile_function_body(
        &mut self,
        node: Node,
        name: &str,
        sig: &ParsedSig,
    ) -> Result<Function, String> {
        let body = node
            .child_by_field_name("body")
            .ok_or_else(|| self.err_node(node, "unsupported function without body"))?;
        let param_names: Vec<String> = sig
            .params
            .iter()
            .map(|p| p.name.clone().unwrap_or_else(|| "_".to_string()))
            .collect();
        let result_meta: Vec<(String, String)> = sig
            .results
            .iter()
            .map(|(n, t, _)| (n.clone(), t.source()))
            .collect();
        let result_tys: Vec<(String, Ty)> = sig
            .results
            .iter()
            .map(|(n, t, _)| (n.clone(), t.clone()))
            .collect();

        let saved_code = std::mem::take(&mut self.code);
        let saved_scopes_len = self.scopes.len();
        let saved_depth = self.scope_depth;
        let saved_control = std::mem::take(&mut self.control);
        let saved_pending = std::mem::take(&mut self.pending_jumps);
        let saved_results = std::mem::replace(&mut self.fn_results, result_tys.clone());
        let saved_name = std::mem::replace(&mut self.current_func_name, name.to_string());

        self.scope_depth = 0;
        self.code = Vec::new();
        self.push_scope();
        for p in &sig.params {
            if let Some(pname) = &p.name {
                if pname != "_" {
                    self.current_scope().vars.insert(
                        pname.clone(),
                        Symbol {
                            runtime_name: pname.clone(),
                            ty: p.ty.clone(),
                            kind: SymKind::Var,
                            cval: None,
                        },
                    );
                }
            }
        }
        for (rname, rty, _) in &sig.results {
            if !rname.is_empty() && rname != "_" {
                self.current_scope().vars.insert(
                    rname.clone(),
                    Symbol {
                        runtime_name: rname.clone(),
                        ty: rty.clone(),
                        kind: SymKind::Var,
                        cval: None,
                    },
                );
            }
        }
        let body_res = self.compile_block_contents(body);
        if let Err(e) = body_res {
            return Err(e);
        }
        if !result_tys.is_empty() && !self.block_terminates(body) {
            return Err(self.err_node(node, "missing return"));
        }
        let needs_return = !matches!(self.code.last(), Some(Instr::Return(_)));
        if needs_return {
            self.emit(Instr::Return(0));
        }
        let code = std::mem::replace(&mut self.code, saved_code);
        self.scopes.truncate(saved_scopes_len);
        self.scope_depth = saved_depth;
        self.control = saved_control;
        self.pending_jumps = saved_pending;
        self.fn_results = saved_results;
        self.current_func_name = saved_name;
        Ok(Function {
            params: param_names,
            results: result_meta,
            code,
        })
    }

    fn stmts_terminate(&self, stmts: &[Node]) -> bool {
        let last = stmts
            .iter()
            .rev()
            .find(|s| !matches!(s.kind(), "empty_statement" | "comment"));
        match last {
            Some(stmt) => self.stmt_terminates(*stmt),
            None => false,
        }
    }

    fn block_terminates(&self, block: Node) -> bool {
        let stmts = self.collect_stmts(block);
        self.stmts_terminate(&stmts)
    }

    fn stmt_terminates(&self, stmt: Node) -> bool {
        match stmt.kind() {
            "return_statement" => true,
            "block" => self.block_terminates(stmt),
            "if_statement" => {
                let cons = stmt.child_by_field_name("consequence");
                let alt = stmt.child_by_field_name("alternative");
                match (cons, alt) {
                    (Some(c), Some(a)) => {
                        self.block_terminates(c)
                            && if a.kind() == "if_statement" {
                                self.stmt_terminates(a)
                            } else {
                                self.block_terminates(a)
                            }
                    }
                    _ => false,
                }
            }
            "expression_switch_statement" => {
                let mut clauses: Vec<Node> = Vec::new();
                let mut default_idx: Option<usize> = None;
                for child in named_children(stmt) {
                    match child.kind() {
                        "expression_case" => clauses.push(child),
                        "default_case" => {
                            if default_idx.is_none() {
                                default_idx = Some(clauses.len());
                            }
                            clauses.push(child);
                        }
                        _ => {}
                    }
                }
                if default_idx.is_none() {
                    return false;
                }
                let mut terms = vec![false; clauses.len()];
                for i in (0..clauses.len()).rev() {
                    let stmts = self.clause_stmts(clauses[i]);
                    let last = stmts
                        .iter()
                        .rev()
                        .find(|s| !matches!(s.kind(), "empty_statement" | "comment"));
                    if let Some(last_stmt) = last {
                        if last_stmt.kind() == "fallthrough_statement" {
                            terms[i] = if i + 1 < clauses.len() {
                                terms[i + 1]
                            } else {
                                false
                            };
                        } else {
                            terms[i] = self.stmt_terminates(*last_stmt);
                        }
                    }
                }
                terms.iter().all(|t| *t)
            }
            "for_statement" => {
                let body = match stmt.child_by_field_name("body") {
                    Some(b) => b,
                    None => return false,
                };
                let mut has_condition = false;
                for child in named_children(stmt) {
                    if child.id() == body.id() {
                        continue;
                    }
                    match child.kind() {
                        "for_clause" => {
                            if child.child_by_field_name("condition").is_some() {
                                has_condition = true;
                            }
                        }
                        "range_clause" => has_condition = true,
                        _ => has_condition = true,
                    }
                }
                if !has_condition && !self.node_contains_kind(body, "break_statement") {
                    true
                } else {
                    false
                }
            }
            "labeled_statement" => named_children(stmt)
                .into_iter()
                .find(|n| n.kind() != "label_name")
                .is_some_and(|s| self.stmt_terminates(s)),
            _ => false,
        }
    }
}
