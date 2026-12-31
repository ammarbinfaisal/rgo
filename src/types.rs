use std::collections::HashMap;
use tree_sitter::Node;

pub fn check(root: Node<'_>, source: &str) -> Result<(), String> {
    Checker::new(source).check_file(root)
}

#[derive(Clone, Debug, PartialEq)]
enum Ty {
    Unknown,
    UntypedInt,
    UntypedFloat,
    UntypedRune,
    UntypedComplex,
    UntypedBool,
    UntypedString,
    UntypedNil,
    Int,
    Float,
    Bool,
    String,
    Complex,
    Pointer(Box<Ty>),
    Slice(Box<Ty>),
    Array(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Chan(Box<Ty>),
    Func(FuncTy),
    Struct,
    Interface,
    Tuple(Vec<Ty>),
}

#[derive(Clone, Debug, PartialEq)]
struct FuncTy {
    params: Vec<Ty>,
    variadic: Option<Box<Ty>>,
    results: Vec<Ty>,
}

#[derive(Clone, Debug)]
struct Binding {
    ty: Ty,
    is_const: bool,
}

#[derive(Clone, Debug)]
struct FnCtx {
    results: Vec<Ty>,
    named: bool,
}

struct ParsedParams {
    fixed: Vec<(Option<String>, Ty)>,
    variadic: Option<(Option<String>, Ty)>,
}

struct ParsedSig {
    sig: FuncTy,
    param_bindings: Vec<(String, Ty)>,
    result_bindings: Vec<(String, Ty)>,
    named_results: bool,
}

struct FuncDecl<'a> {
    param_bindings: Vec<(String, Ty)>,
    result_bindings: Vec<(String, Ty)>,
    results: Vec<Ty>,
    named_results: bool,
    body: Node<'a>,
}

#[derive(Clone, Copy)]
struct ArgNode<'a> {
    node: Node<'a>,
    spread: bool,
}

struct ArgTy {
    ty: Ty,
    spread: bool,
}

fn err(line: usize, msg: impl Into<String>) -> String {
    format!("line {}: {}", line, msg.into())
}

fn line_of(node: Node<'_>) -> usize {
    node.start_position().row + 1
}

fn all_children<'a>(node: Node<'a>) -> Vec<Node<'a>> {
    let mut cursor = node.walk();
    let mut out = Vec::new();
    if cursor.goto_first_child() {
        loop {
            out.push(cursor.node());
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    out
}

fn named_children<'a>(node: Node<'a>) -> Vec<Node<'a>> {
    all_children(node)
        .into_iter()
        .filter(|n| n.is_named())
        .collect()
}

fn field_children<'a>(node: Node<'a>, field: &str) -> Vec<Node<'a>> {
    let mut cursor = node.walk();
    let mut out = Vec::new();
    if cursor.goto_first_child() {
        loop {
            if cursor.field_name() == Some(field) {
                let child = cursor.node();
                if child.is_named() {
                    out.push(child);
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    out
}

fn child_field<'a>(node: Node<'a>, field: &str) -> Option<Node<'a>> {
    node.child_by_field_name(field)
        .or_else(|| field_children(node, field).into_iter().next())
}

fn expr_list_nodes<'a>(node: Node<'a>) -> Vec<Node<'a>> {
    if node.kind() == "expression_list" {
        named_children(node)
    } else {
        vec![node]
    }
}

fn unwrap_element<'a>(mut node: Node<'a>) -> Node<'a> {
    while matches!(node.kind(), "literal_element" | "variadic_argument") {
        match named_children(node).into_iter().next() {
            Some(inner) => node = inner,
            None => break,
        }
    }
    node
}

fn collect_args<'a>(args_node: Node<'a>, source: &str) -> Vec<ArgNode<'a>> {
    let mut args: Vec<ArgNode<'a>> = Vec::new();
    for child in all_children(args_node) {
        if child.is_named() {
            if child.kind() == "variadic_argument" {
                let inner = named_children(child).into_iter().next().unwrap_or(child);
                args.push(ArgNode {
                    node: inner,
                    spread: true,
                });
            } else if child.kind() == "argument_list" {
                args.extend(collect_args(child, source));
            } else {
                args.push(ArgNode {
                    node: child,
                    spread: false,
                });
            }
        } else if source[child.byte_range()].trim() == "..."
            && let Some(last) = args.last_mut()
        {
            last.spread = true;
        }
    }
    args
}

fn is_type_node_kind(kind: &str) -> bool {
    matches!(
        kind,
        "slice_type"
            | "array_type"
            | "map_type"
            | "pointer_type"
            | "channel_type"
            | "function_type"
            | "interface_type"
            | "struct_type"
            | "qualified_type"
            | "generic_type"
            | "parenthesized_type"
    )
}

fn is_builtin(name: &str) -> bool {
    matches!(
        name,
        "len"
            | "cap"
            | "append"
            | "copy"
            | "delete"
            | "make"
            | "new"
            | "close"
            | "panic"
            | "recover"
            | "print"
            | "println"
            | "min"
            | "max"
            | "real"
            | "imag"
            | "complex"
            | "clear"
    )
}

fn default_type(ty: Ty) -> Ty {
    match ty {
        Ty::UntypedInt | Ty::UntypedRune => Ty::Int,
        Ty::UntypedFloat => Ty::Float,
        Ty::UntypedComplex => Ty::Complex,
        Ty::UntypedBool => Ty::Bool,
        Ty::UntypedString => Ty::String,
        Ty::UntypedNil => Ty::Unknown,
        other => other,
    }
}

fn concrete_numeric(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Int
            | Ty::UntypedInt
            | Ty::UntypedRune
            | Ty::Float
            | Ty::UntypedFloat
            | Ty::Complex
            | Ty::UntypedComplex
    )
}

fn integer_like(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Int | Ty::UntypedInt | Ty::UntypedRune | Ty::Unknown | Ty::Interface
    )
}

fn bool_like(ty: &Ty) -> bool {
    matches!(ty, Ty::Bool | Ty::UntypedBool | Ty::Unknown | Ty::Interface)
}

fn numeric_or_unknown(ty: &Ty) -> bool {
    concrete_numeric(ty) || matches!(ty, Ty::Unknown | Ty::Interface)
}

fn typed_numeric(ty: &Ty) -> bool {
    matches!(ty, Ty::Int | Ty::Float | Ty::Complex)
}

fn numeric_combine(l: &Ty, r: &Ty) -> Result<Ty, String> {
    if !concrete_numeric(l) || !concrete_numeric(r) {
        return Err("invalid numeric operation".to_string());
    }
    match (typed_numeric(l), typed_numeric(r)) {
        (true, true) => {
            let same = matches!(
                (l, r),
                (Ty::Int, Ty::Int) | (Ty::Float, Ty::Float) | (Ty::Complex, Ty::Complex)
            );
            if same {
                Ok(l.clone())
            } else {
                Err("mismatched types in numeric operation".to_string())
            }
        }
        (true, false) => Ok(l.clone()),
        (false, true) => Ok(r.clone()),
        (false, false) => {
            if matches!(l, Ty::UntypedComplex) || matches!(r, Ty::UntypedComplex) {
                Ok(Ty::UntypedComplex)
            } else if matches!(l, Ty::UntypedFloat) || matches!(r, Ty::UntypedFloat) {
                Ok(Ty::UntypedFloat)
            } else {
                Ok(Ty::UntypedInt)
            }
        }
    }
}

fn integer_combine(l: &Ty, r: &Ty) -> Ty {
    if matches!(l, Ty::Int) || matches!(r, Ty::Int) {
        Ty::Int
    } else {
        Ty::UntypedInt
    }
}

fn func_assignable(from: &FuncTy, to: &FuncTy) -> bool {
    if from.params.len() != to.params.len() || from.results.len() != to.results.len() {
        return false;
    }
    match (&from.variadic, &to.variadic) {
        (Some(a), Some(b)) if assignable(a, b) => {}
        (None, None) => {}
        _ => return false,
    }
    from.params
        .iter()
        .zip(&to.params)
        .all(|(a, b)| assignable(a, b))
        && from
            .results
            .iter()
            .zip(&to.results)
            .all(|(a, b)| assignable(a, b))
}

fn assignable(from: &Ty, to: &Ty) -> bool {
    if matches!(from, Ty::Unknown | Ty::Interface) || matches!(to, Ty::Unknown | Ty::Interface) {
        return true;
    }
    match (from, to) {
        (Ty::UntypedNil, Ty::UntypedNil) => true,
        (
            Ty::UntypedNil,
            Ty::Pointer(_) | Ty::Slice(_) | Ty::Map(_, _) | Ty::Chan(_) | Ty::Func(_),
        ) => true,
        (Ty::UntypedNil, _) => false,
        (
            Ty::UntypedInt | Ty::UntypedFloat | Ty::UntypedRune | Ty::UntypedComplex,
            Ty::Int
            | Ty::Float
            | Ty::Complex
            | Ty::UntypedInt
            | Ty::UntypedFloat
            | Ty::UntypedRune
            | Ty::UntypedComplex,
        ) => true,
        (Ty::UntypedInt | Ty::UntypedFloat | Ty::UntypedRune | Ty::UntypedComplex, _) => false,
        (Ty::UntypedString, Ty::String | Ty::UntypedString) => true,
        (Ty::UntypedString, _) => false,
        (Ty::UntypedBool, Ty::Bool | Ty::UntypedBool) => true,
        (Ty::UntypedBool, _) => false,
        (Ty::Int, Ty::Int) | (Ty::Float, Ty::Float) | (Ty::Bool, Ty::Bool) => true,
        (Ty::String, Ty::String) | (Ty::Complex, Ty::Complex) => true,
        (Ty::Struct, Ty::Struct) => true,
        (Ty::Pointer(a), Ty::Pointer(b)) => assignable(a, b),
        (Ty::Slice(a), Ty::Slice(b)) => assignable(a, b),
        (Ty::Array(a), Ty::Array(b)) => assignable(a, b),
        (Ty::Map(k1, v1), Ty::Map(k2, v2)) => assignable(k1, k2) && assignable(v1, v2),
        (Ty::Chan(a), Ty::Chan(b)) => assignable(a, b),
        (Ty::Func(a), Ty::Func(b)) => func_assignable(a, b),
        (Ty::Tuple(a), Ty::Tuple(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| assignable(x, y))
        }
        _ => false,
    }
}

fn same_comparable_category(l: &Ty, r: &Ty) -> bool {
    matches!(
        (l, r),
        (Ty::Pointer(_), Ty::Pointer(_))
            | (Ty::Slice(_), Ty::Slice(_))
            | (Ty::Array(_), Ty::Array(_))
            | (Ty::Map(_, _), Ty::Map(_, _))
            | (Ty::Chan(_), Ty::Chan(_))
            | (Ty::Func(_), Ty::Func(_))
            | (Ty::Struct, Ty::Struct)
            | (Ty::Tuple(_), Ty::Tuple(_))
    )
}

fn binary_ty(op: &str, l: &Ty, r: &Ty) -> Result<Ty, String> {
    let wild_l = matches!(l, Ty::Unknown | Ty::Interface);
    let wild_r = matches!(r, Ty::Unknown | Ty::Interface);
    match op {
        "&&" | "||" => {
            if bool_like(l) && bool_like(r) {
                Ok(Ty::Bool)
            } else {
                Err(format!(
                    "invalid logical operation: {op} requires bool operands"
                ))
            }
        }
        "==" | "!=" | "<" | "<=" | ">" | ">=" => {
            if wild_l || wild_r {
                return Ok(Ty::Bool);
            }
            if matches!(l, Ty::UntypedNil) || matches!(r, Ty::UntypedNil) {
                if op != "==" && op != "!=" {
                    return Err("nil cannot be ordered".to_string());
                }
                let other = if matches!(l, Ty::UntypedNil) { r } else { l };
                if matches!(
                    other,
                    Ty::UntypedNil
                        | Ty::Pointer(_)
                        | Ty::Slice(_)
                        | Ty::Map(_, _)
                        | Ty::Chan(_)
                        | Ty::Func(_)
                        | Ty::Interface
                        | Ty::Unknown
                ) {
                    return Ok(Ty::Bool);
                }
                return Err("invalid nil comparison".to_string());
            }
            if concrete_numeric(l) || concrete_numeric(r) {
                if concrete_numeric(l) && concrete_numeric(r) {
                    numeric_combine(l, r)?;
                    return Ok(Ty::Bool);
                }
                return Err("mismatched types in comparison".to_string());
            }
            let lstr = matches!(l, Ty::String | Ty::UntypedString);
            let rstr = matches!(r, Ty::String | Ty::UntypedString);
            if lstr || rstr {
                if lstr && rstr {
                    return Ok(Ty::Bool);
                }
                return Err("mismatched types in string comparison".to_string());
            }
            let lbool = matches!(l, Ty::Bool | Ty::UntypedBool);
            let rbool = matches!(r, Ty::Bool | Ty::UntypedBool);
            if lbool || rbool {
                if lbool && rbool {
                    if op != "==" && op != "!=" {
                        return Err("bool values cannot be ordered".to_string());
                    }
                    return Ok(Ty::Bool);
                }
                return Err("mismatched types in bool comparison".to_string());
            }
            if same_comparable_category(l, r) {
                if op != "==" && op != "!=" {
                    return Err("values are not ordered".to_string());
                }
                return Ok(Ty::Bool);
            }
            Err("mismatched types in comparison".to_string())
        }
        "+" => {
            if wild_l || wild_r {
                return Ok(Ty::Unknown);
            }
            let lstr = matches!(l, Ty::String | Ty::UntypedString);
            let rstr = matches!(r, Ty::String | Ty::UntypedString);
            if lstr || rstr {
                if lstr && rstr {
                    let typed = matches!(l, Ty::String) || matches!(r, Ty::String);
                    return Ok(if typed { Ty::String } else { Ty::UntypedString });
                }
                return Err("mismatched types in string concatenation".to_string());
            }
            if concrete_numeric(l) && concrete_numeric(r) {
                numeric_combine(l, r)
            } else {
                Err("invalid operands for +".to_string())
            }
        }
        "-" | "*" | "/" => {
            if wild_l || wild_r {
                return Ok(Ty::Unknown);
            }
            if concrete_numeric(l) && concrete_numeric(r) {
                numeric_combine(l, r)
            } else {
                Err(format!("invalid operands for {op}"))
            }
        }
        "%" | "&" | "|" | "^" | "&^" => {
            if wild_l || wild_r {
                return Ok(Ty::Unknown);
            }
            let lint = matches!(l, Ty::Int | Ty::UntypedInt | Ty::UntypedRune);
            let rint = matches!(r, Ty::Int | Ty::UntypedInt | Ty::UntypedRune);
            if lint && rint {
                Ok(integer_combine(l, r))
            } else {
                Err(format!("invalid operands for {op}"))
            }
        }
        "<<" | ">>" => {
            if wild_l || wild_r {
                return Ok(Ty::Unknown);
            }
            let lint = matches!(l, Ty::Int | Ty::UntypedInt | Ty::UntypedRune);
            let rint = matches!(r, Ty::Int | Ty::UntypedInt | Ty::UntypedRune);
            if lint && rint {
                let result = if matches!(l, Ty::Int) {
                    Ty::Int
                } else {
                    Ty::UntypedInt
                };
                Ok(result)
            } else {
                Err(format!("invalid operands for shift {op}"))
            }
        }
        _ => Ok(Ty::Unknown),
    }
}

struct Checker<'a> {
    source: &'a str,
    scopes: Vec<HashMap<String, Binding>>,
    funcs: HashMap<String, FuncTy>,
    type_defs: HashMap<String, Ty>,
    fn_stack: Vec<FnCtx>,
}

impl<'a> Checker<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            scopes: Vec::new(),
            funcs: HashMap::new(),
            type_defs: HashMap::new(),
            fn_stack: Vec::new(),
        }
    }

    fn text<'b>(&'b self, node: Node<'_>) -> &'b str {
        &self.source[node.byte_range()]
    }

    fn lookup(&self, name: &str) -> Option<Binding> {
        for scope in self.scopes.iter().rev() {
            if let Some(binding) = scope.get(name) {
                return Some(binding.clone());
            }
        }
        None
    }

    fn declare_var(&mut self, name: &str, ty: Ty, is_const: bool) {
        if name == "_" {
            return;
        }
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), Binding { ty, is_const });
        }
    }

    fn check_file(&mut self, root: Node<'_>) -> Result<(), String> {
        self.scopes.push(HashMap::new());

        for child in named_children(root) {
            if child.kind() == "import_declaration" {
                self.collect_imports(child);
            }
        }

        for child in named_children(root) {
            if child.kind() == "type_declaration" {
                self.collect_type_decl(child);
            }
        }

        let mut decls: Vec<FuncDecl<'_>> = Vec::new();
        for child in named_children(root) {
            match child.kind() {
                "function_declaration" => {
                    if let Some((name, decl)) = self.collect_func_decl(child) {
                        self.funcs.insert(name, decl.sig.sig.clone());
                        decls.push(FuncDecl {
                            param_bindings: decl.sig.param_bindings,
                            result_bindings: decl.sig.result_bindings,
                            results: decl.sig.sig.results,
                            named_results: decl.sig.named_results,
                            body: decl.body,
                        });
                    }
                }
                "method_declaration" => {
                    if let Some(decl) = self.collect_method_decl(child) {
                        decls.push(decl);
                    }
                }
                _ => {}
            }
        }

        for child in named_children(root) {
            match child.kind() {
                "const_declaration" => self.check_const_decl(child)?,
                "var_declaration" => self.check_var_decl(child)?,
                _ => {}
            }
        }

        for decl in &decls {
            self.check_decl_body(decl)?;
        }
        Ok(())
    }

    fn collect_imports(&mut self, node: Node<'_>) {
        for child in named_children(node) {
            if child.kind() == "import_spec" {
                let path_node = child_field(child, "path").or_else(|| {
                    named_children(child).into_iter().find(|n| {
                        matches!(
                            n.kind(),
                            "interpreted_string_literal" | "raw_string_literal"
                        )
                    })
                });
                if let Some(p) = path_node {
                    let raw = self.text(p).trim_matches(|c| c == '"' || c == '`');
                    let name = raw.rsplit('/').next().unwrap_or(raw).to_string();
                    if !name.is_empty() {
                        self.declare_var(&name, Ty::Unknown, false);
                    }
                }
            } else if matches!(child.kind(), "import_spec_list" | "import_declaration") {
                self.collect_imports(child);
            }
        }
    }

    fn collect_type_decl(&mut self, node: Node<'_>) {
        for child in named_children(node) {
            match child.kind() {
                "type_spec" | "type_alias" => {
                    if let (Some(name_node), Some(type_node)) =
                        (child_field(child, "name"), child_field(child, "type"))
                    {
                        let name = self.text(name_node).to_string();
                        let ty = self.parse_type(type_node);
                        self.type_defs.insert(name, ty);
                    }
                }
                "type_spec_list" => self.collect_type_decl(child),
                _ => {}
            }
        }
    }

    fn collect_func_decl<'b>(&self, node: Node<'b>) -> Option<(String, FuncDeclSig<'b>)> {
        let name_node = child_field(node, "name")?;
        let name = self.text(name_node).to_string();
        let params_node = child_field(node, "parameters").or_else(|| {
            named_children(node)
                .into_iter()
                .find(|n| n.kind() == "parameter_list")
        });
        let result_node = child_field(node, "result");
        let parsed = self.parse_signature(params_node, result_node);
        let body = child_field(node, "body").or_else(|| {
            named_children(node)
                .into_iter()
                .find(|n| n.kind() == "block")
        })?;
        Some((name, FuncDeclSig { sig: parsed, body }))
    }

    fn collect_method_decl<'b>(&self, node: Node<'b>) -> Option<FuncDecl<'b>> {
        let receiver_node = child_field(node, "receiver")?;
        let recv = self.parse_param_entries(receiver_node);
        let mut receiver_bindings = Vec::new();
        for (name, ty) in recv.fixed {
            if let Some(n) = name {
                receiver_bindings.push((n, ty));
            }
        }
        if let Some((Some(n), ty)) = recv.variadic {
            receiver_bindings.push((n, Ty::Slice(Box::new(ty))));
        }
        let params_node = child_field(node, "parameters").or_else(|| {
            named_children(node)
                .into_iter()
                .find(|n| n.kind() == "parameter_list")
        });
        let result_node = child_field(node, "result");
        let mut parsed = self.parse_signature(params_node, result_node);
        receiver_bindings.extend(parsed.param_bindings);
        parsed.param_bindings = receiver_bindings;
        let body = child_field(node, "body").or_else(|| {
            named_children(node)
                .into_iter()
                .find(|n| n.kind() == "block")
        })?;
        Some(FuncDecl {
            param_bindings: parsed.param_bindings,
            result_bindings: parsed.result_bindings,
            results: parsed.sig.results,
            named_results: parsed.named_results,
            body,
        })
    }

    fn parse_type(&self, node: Node<'_>) -> Ty {
        match node.kind() {
            "type_identifier" | "identifier" => {
                let name = self.text(node).trim();
                if let Some(ty) = self.type_name_type(name) {
                    ty
                } else if let Some(ty) = self.type_defs.get(name) {
                    ty.clone()
                } else {
                    Ty::Unknown
                }
            }
            "pointer_type" | "parenthesized_type" => {
                let inner =
                    child_field(node, "type").or_else(|| named_children(node).into_iter().next());
                inner
                    .map(|n| Ty::Pointer(Box::new(self.parse_type(n))))
                    .unwrap_or(Ty::Unknown)
            }
            "slice_type" => {
                let elem = child_field(node, "element")
                    .or_else(|| named_children(node).into_iter().last());
                elem.map(|n| Ty::Slice(Box::new(self.parse_type(n))))
                    .unwrap_or(Ty::Unknown)
            }
            "array_type" => {
                let elem = child_field(node, "element")
                    .or_else(|| named_children(node).into_iter().last());
                elem.map(|n| Ty::Array(Box::new(self.parse_type(n))))
                    .unwrap_or(Ty::Unknown)
            }
            "map_type" => {
                let key = child_field(node, "key");
                let value = child_field(node, "value");
                match (key, value) {
                    (Some(k), Some(v)) => {
                        Ty::Map(Box::new(self.parse_type(k)), Box::new(self.parse_type(v)))
                    }
                    _ => Ty::Unknown,
                }
            }
            "channel_type" => {
                let value =
                    child_field(node, "value").or_else(|| named_children(node).into_iter().last());
                value
                    .map(|n| Ty::Chan(Box::new(self.parse_type(n))))
                    .unwrap_or(Ty::Unknown)
            }
            "function_type" => {
                let params = child_field(node, "parameters").or_else(|| {
                    named_children(node)
                        .into_iter()
                        .find(|n| n.kind() == "parameter_list")
                });
                let result = child_field(node, "result");
                Ty::Func(self.parse_signature(params, result).sig)
            }
            "struct_type" => Ty::Struct,
            "interface_type" => Ty::Interface,
            "generic_type" | "qualified_type" => Ty::Unknown,
            _ => Ty::Unknown,
        }
    }

    fn type_name_type(&self, name: &str) -> Option<Ty> {
        let ty = match name {
            "int" | "int8" | "int16" | "int32" | "int64" | "uint" | "uint8" | "uint16"
            | "uint32" | "uint64" | "uintptr" | "byte" | "rune" => Ty::Int,
            "float32" | "float64" => Ty::Float,
            "complex64" | "complex128" => Ty::Complex,
            "string" => Ty::String,
            "bool" => Ty::Bool,
            "error" | "any" => Ty::Interface,
            _ => return self.type_defs.get(name).cloned(),
        };
        Some(ty)
    }

    fn parse_param_entries(&self, list: Node<'_>) -> ParsedParams {
        let mut params = ParsedParams {
            fixed: Vec::new(),
            variadic: None,
        };
        for decl in named_children(list) {
            if !matches!(
                decl.kind(),
                "parameter_declaration" | "variadic_parameter_declaration"
            ) {
                continue;
            }
            let is_variadic =
                decl.kind() == "variadic_parameter_declaration" || self.text(decl).contains("...");
            let mut names: Vec<String> = field_children(decl, "name")
                .into_iter()
                .map(|n| self.text(n).to_string())
                .collect();
            if names.is_empty() {
                names = named_children(decl)
                    .into_iter()
                    .filter(|n| matches!(n.kind(), "identifier" | "blank_identifier"))
                    .map(|n| self.text(n).to_string())
                    .collect();
            }
            let type_node = child_field(decl, "type").or_else(|| {
                named_children(decl)
                    .into_iter()
                    .rfind(|n| !matches!(n.kind(), "identifier" | "blank_identifier"))
                    .or_else(|| named_children(decl).into_iter().last())
            });
            let ty = type_node.map(|n| self.parse_type(n)).unwrap_or(Ty::Unknown);
            if is_variadic {
                params.variadic = Some((names.into_iter().next(), ty));
            } else if names.is_empty() {
                params.fixed.push((None, ty));
            } else {
                for name in names {
                    params.fixed.push((Some(name), ty.clone()));
                }
            }
        }
        params
    }

    fn parse_signature(
        &self,
        params_node: Option<Node<'_>>,
        result_node: Option<Node<'_>>,
    ) -> ParsedSig {
        let pp = params_node
            .map(|n| self.parse_param_entries(n))
            .unwrap_or(ParsedParams {
                fixed: Vec::new(),
                variadic: None,
            });
        let params: Vec<Ty> = pp.fixed.iter().map(|(_, t)| t.clone()).collect();
        let variadic = pp.variadic.as_ref().map(|(_, t)| Box::new(t.clone()));
        let mut param_bindings = Vec::new();
        for (name, ty) in &pp.fixed {
            if let Some(n) = name
                && n != "_"
            {
                param_bindings.push((n.clone(), ty.clone()));
            }
        }
        if let Some((Some(n), ty)) = &pp.variadic
            && n != "_"
        {
            param_bindings.push((n.clone(), Ty::Slice(Box::new(ty.clone()))));
        }

        let mut results = Vec::new();
        let mut result_bindings = Vec::new();
        let mut named_results = false;
        if let Some(rn) = result_node {
            if rn.kind() == "parameter_list" {
                let rp = self.parse_param_entries(rn);
                results = rp.fixed.iter().map(|(_, t)| t.clone()).collect();
                named_results = !rp.fixed.is_empty() && rp.fixed.iter().all(|(n, _)| n.is_some());
                if named_results {
                    for (cn, ty) in rp.fixed {
                        if let Some(n) = cn
                            && n != "_"
                        {
                            result_bindings.push((n, ty));
                        }
                    }
                }
            } else {
                results.push(self.parse_type(rn));
            }
        }
        let sig = FuncTy {
            params,
            variadic,
            results,
        };
        ParsedSig {
            sig,
            param_bindings,
            result_bindings,
            named_results,
        }
    }

    fn check_decl_body(&mut self, decl: &FuncDecl<'_>) -> Result<(), String> {
        self.scopes.push(HashMap::new());
        for (name, ty) in &decl.param_bindings {
            if name != "_" {
                self.declare_var(name, ty.clone(), false);
            }
        }
        for (name, ty) in &decl.result_bindings {
            if name != "_" {
                self.declare_var(name, ty.clone(), false);
            }
        }
        self.fn_stack.push(FnCtx {
            results: decl.results.clone(),
            named: decl.named_results,
        });
        let res = self.check_block(decl.body);
        self.fn_stack.pop();
        self.scopes.pop();
        res
    }

    fn check_block(&mut self, node: Node<'_>) -> Result<(), String> {
        self.scopes.push(HashMap::new());
        let res = self.check_block_inner(node);
        self.scopes.pop();
        res
    }

    fn check_block_inner(&mut self, node: Node<'_>) -> Result<(), String> {
        for child in named_children(node) {
            if child.kind() == "statement_list" {
                self.check_statement_list(child)?;
            } else {
                self.check_statement(child)?;
            }
        }
        Ok(())
    }

    fn check_statement_list(&mut self, node: Node<'_>) -> Result<(), String> {
        for stmt in named_children(node) {
            self.check_statement(stmt)?;
        }
        Ok(())
    }

    fn check_statement(&mut self, node: Node<'_>) -> Result<(), String> {
        match node.kind() {
            "block" => self.check_block(node),
            "statement_list" => self.check_statement_list(node),
            "var_declaration" => self.check_var_decl(node),
            "const_declaration" => self.check_const_decl(node),
            "type_declaration" => {
                self.collect_type_decl(node);
                Ok(())
            }
            "short_var_declaration" => self.check_short_var(node),
            "assignment_statement" => self.check_assignment(node),
            "inc_statement" | "dec_statement" => self.check_inc_dec(node),
            "expression_statement" => {
                if let Some(first) = named_children(node).into_iter().next() {
                    if first.kind() == "send_statement" {
                        self.check_send(first)
                    } else {
                        let _ = self.expr(first)?;
                        Ok(())
                    }
                } else {
                    Ok(())
                }
            }
            "send_statement" => self.check_send(node),
            "if_statement" => self.check_if(node),
            "for_statement" => self.check_for(node),
            "expression_switch_statement" | "type_switch_statement" | "switch_statement" => {
                self.check_switch(node)
            }
            "select_statement" => Ok(()),
            "return_statement" => self.check_return(node),
            "defer_statement" | "go_statement" => {
                if let Some(child) = named_children(node).into_iter().next() {
                    let _ = self.expr(child)?;
                }
                Ok(())
            }
            "labeled_statement" => {
                for child in named_children(node) {
                    if child.kind() != "label_name" {
                        self.check_statement(child)?;
                    }
                }
                Ok(())
            }
            "empty_statement"
            | "break_statement"
            | "continue_statement"
            | "goto_statement"
            | "fallthrough_statement" => Ok(()),
            _ => Ok(()),
        }
    }

    fn check_const_decl(&mut self, node: Node<'_>) -> Result<(), String> {
        let mut prev_ty: Option<Ty> = None;
        for spec in named_children(node) {
            if spec.kind() != "const_spec" {
                continue;
            }
            self.check_const_spec(spec, &mut prev_ty)?;
        }
        Ok(())
    }

    fn check_const_spec(&mut self, spec: Node<'_>, prev_ty: &mut Option<Ty>) -> Result<(), String> {
        let mut names: Vec<String> = field_children(spec, "name")
            .into_iter()
            .map(|n| self.text(n).to_string())
            .collect();
        if names.is_empty() {
            names = named_children(spec)
                .into_iter()
                .filter(|n| matches!(n.kind(), "identifier" | "blank_identifier"))
                .map(|n| self.text(n).to_string())
                .collect();
        }
        let declared = child_field(spec, "type").map(|n| self.parse_type(n));
        let value_node = child_field(spec, "value");
        let line = line_of(spec);
        if let Some(vn) = value_node {
            let exprs = expr_list_nodes(vn);
            let vals = self.rhs_values(&exprs, names.len().max(1), line)?;
            let mut first_ty = None;
            for (i, name) in names.iter().enumerate() {
                let val_ty = vals.get(i).cloned().unwrap_or(Ty::Unknown);
                let bind_ty = if let Some(t) = &declared {
                    if !assignable(&val_ty, t) {
                        return Err(err(line, "constant value has wrong type"));
                    }
                    t.clone()
                } else {
                    val_ty
                };
                if first_ty.is_none() {
                    first_ty = Some(bind_ty.clone());
                }
                self.declare_var(name, bind_ty, true);
            }
            *prev_ty = declared.or(first_ty);
        } else {
            let ty = declared
                .or_else(|| prev_ty.clone())
                .unwrap_or(Ty::UntypedInt);
            for name in names {
                self.declare_var(&name, ty.clone(), true);
            }
            *prev_ty = Some(ty);
        }
        Ok(())
    }

    fn check_var_decl(&mut self, node: Node<'_>) -> Result<(), String> {
        for spec in named_children(node) {
            if spec.kind() == "var_spec" {
                self.check_var_spec(spec)?;
            }
        }
        Ok(())
    }

    fn check_var_spec(&mut self, spec: Node<'_>) -> Result<(), String> {
        let mut names: Vec<String> = field_children(spec, "name")
            .into_iter()
            .map(|n| self.text(n).to_string())
            .collect();
        if names.is_empty() {
            names = named_children(spec)
                .into_iter()
                .filter(|n| matches!(n.kind(), "identifier" | "blank_identifier"))
                .map(|n| self.text(n).to_string())
                .collect();
        }
        let declared = child_field(spec, "type").map(|n| self.parse_type(n));
        let value_node = child_field(spec, "value");
        let line = line_of(spec);
        if let Some(vn) = value_node {
            let exprs = expr_list_nodes(vn);
            let vals = self.rhs_values(&exprs, names.len(), line)?;
            for (i, name) in names.iter().enumerate() {
                let val_ty = vals.get(i).cloned().unwrap_or(Ty::Unknown);
                let bind_ty = if let Some(t) = &declared {
                    if !assignable(&val_ty, t) {
                        return Err(err(line, "cannot use value as declared variable type"));
                    }
                    t.clone()
                } else {
                    default_type(val_ty)
                };
                self.declare_var(name, bind_ty, false);
            }
        } else if let Some(t) = declared {
            for name in names {
                self.declare_var(&name, t.clone(), false);
            }
        } else {
            for name in names {
                self.declare_var(&name, Ty::Unknown, false);
            }
        }
        Ok(())
    }

    fn rhs_values(
        &mut self,
        exprs: &[Node<'_>],
        want: usize,
        line: usize,
    ) -> Result<Vec<Ty>, String> {
        if exprs.len() == 1 {
            let node = exprs[0];
            if want == 2
                && let Some((first, second)) = self.try_comma_ok(node)?
            {
                return Ok(vec![first, second]);
            }
            let ty = self.expr(node)?;
            if let Ty::Tuple(ts) = ty {
                if want == 1 {
                    return Err(err(
                        line,
                        "multiple-value expression in single-value context",
                    ));
                }
                if ts.len() != want {
                    return Err(err(
                        line,
                        format!(
                            "assignment mismatch: {} variables but {} values",
                            want,
                            ts.len()
                        ),
                    ));
                }
                return Ok(ts);
            }
            if want == 1 {
                return Ok(vec![ty]);
            }
            return Err(err(
                line,
                format!("assignment mismatch: {} variables but 1 value", want),
            ));
        }
        if exprs.len() != want {
            return Err(err(
                line,
                format!(
                    "assignment mismatch: {} variables but {} values",
                    want,
                    exprs.len()
                ),
            ));
        }
        let mut vals = Vec::new();
        for e in exprs {
            let ty = self.expr(*e)?;
            if matches!(ty, Ty::Tuple(_)) {
                return Err(err(
                    line_of(*e),
                    "multiple-value expression in single-value context",
                ));
            }
            vals.push(ty);
        }
        Ok(vals)
    }

    fn try_comma_ok(&mut self, node: Node<'_>) -> Result<Option<(Ty, Ty)>, String> {
        match node.kind() {
            "index_expression" => {
                let (result, comma) = self.index_eval_parts(node)?;
                let _ = result;
                Ok(comma)
            }
            "type_assertion_expression" => {
                let operand = child_field(node, "operand")
                    .or_else(|| named_children(node).into_iter().next());
                if let Some(op) = operand {
                    let _ = self.expr(op)?;
                }
                let asserted = child_field(node, "type")
                    .map(|n| self.parse_type(n))
                    .unwrap_or(Ty::Unknown);
                Ok(Some((asserted, Ty::Bool)))
            }
            "unary_expression" => {
                let operand = child_field(node, "operand")
                    .or_else(|| named_children(node).into_iter().last());
                let Some(op_node) = operand else {
                    return Ok(None);
                };
                let op = self.source[node.start_byte()..op_node.start_byte()]
                    .trim()
                    .to_string();
                if op == "<-" {
                    let ty = self.expr(node)?;
                    Ok(Some((ty, Ty::Bool)))
                } else {
                    Ok(None)
                }
            }
            _ => Ok(None),
        }
    }

    fn check_short_var(&mut self, node: Node<'_>) -> Result<(), String> {
        let left = child_field(node, "left").or_else(|| named_children(node).into_iter().next());
        let right = child_field(node, "right").or_else(|| named_children(node).into_iter().nth(1));
        let (Some(left), Some(right)) = (left, right) else {
            return Ok(());
        };
        let lhs = expr_list_nodes(left);
        let rhs = expr_list_nodes(right);
        let line = line_of(node);
        let vals = self.rhs_values(&rhs, lhs.len(), line)?;
        for (i, lhs_node) in lhs.iter().enumerate() {
            let raw = unwrap_element(*lhs_node);
            if raw.kind() == "identifier" {
                let name = self.text(raw).trim().to_string();
                if name == "_" {
                    continue;
                }
                let ty = default_type(vals.get(i).cloned().unwrap_or(Ty::Unknown));
                self.declare_var(&name, ty, false);
            }
        }
        Ok(())
    }

    fn check_assignment(&mut self, node: Node<'_>) -> Result<(), String> {
        let left = child_field(node, "left").or_else(|| named_children(node).into_iter().next());
        let right = child_field(node, "right").or_else(|| named_children(node).into_iter().nth(1));
        let (Some(left), Some(right)) = (left, right) else {
            return Ok(());
        };
        let op = self.source[left.end_byte()..right.start_byte()]
            .trim()
            .to_string();
        let lhs = expr_list_nodes(left);
        let rhs = expr_list_nodes(right);
        let line = line_of(node);
        if op == "=" {
            let vals = self.rhs_values(&rhs, lhs.len(), line)?;
            for (lhs_node, rhs_ty) in lhs.iter().zip(vals) {
                self.assign_to(*lhs_node, rhs_ty, line)?;
            }
            return Ok(());
        }
        if lhs.len() != 1 || rhs.len() != 1 {
            return Err(err(line, "invalid compound assignment"));
        }
        let rhs_ty = self.expr(rhs[0])?;
        if matches!(rhs_ty, Ty::Tuple(_)) {
            return Err(err(
                line,
                "multiple-value expression in single-value context",
            ));
        }
        let lhs_node = unwrap_element(lhs[0]);
        if lhs_node.kind() == "identifier" {
            let name = self.text(lhs_node).trim().to_string();
            if name == "_" {
                return Err(err(line, "cannot assign to blank identifier"));
            }
            if let Some(binding) = self.lookup(&name) {
                if binding.is_const {
                    return Err(err(line, format!("cannot assign to constant {name}")));
                }
                let base_op = op.strip_suffix('=').unwrap_or(&op);
                let result = binary_ty(base_op, &binding.ty, &rhs_ty).map_err(|m| err(line, m))?;
                if !assignable(&result, &binding.ty) {
                    return Err(err(line, format!("cannot assign result to {name}")));
                }
                return Ok(());
            }
            return Ok(());
        }
        let target_ty = self.lvalue_ty(lhs_node)?;
        let base_op = op.strip_suffix('=').unwrap_or(&op);
        let result = binary_ty(base_op, &target_ty, &rhs_ty).map_err(|m| err(line, m))?;
        if !assignable(&result, &target_ty) {
            return Err(err(line, "cannot assign result to target"));
        }
        Ok(())
    }

    fn lvalue_ty(&mut self, node: Node<'_>) -> Result<Ty, String> {
        let node = unwrap_element(node);
        match node.kind() {
            "parenthesized_expression" => {
                if let Some(inner) = named_children(node).into_iter().next() {
                    self.lvalue_ty(inner)
                } else {
                    Ok(Ty::Unknown)
                }
            }
            "identifier" => {
                let name = self.text(node).trim().to_string();
                if name == "_" {
                    return Ok(Ty::Unknown);
                }
                if let Some(binding) = self.lookup(&name) {
                    Ok(binding.ty)
                } else {
                    Ok(Ty::Unknown)
                }
            }
            "index_expression" => {
                let (result, _) = self.index_eval_parts(node)?;
                Ok(result)
            }
            "selector_expression" => {
                if let Some(operand) =
                    child_field(node, "operand").or_else(|| named_children(node).into_iter().next())
                {
                    let _ = self.expr(operand)?;
                }
                Ok(Ty::Unknown)
            }
            "unary_expression" => {
                let ty = self.expr(node)?;
                Ok(ty)
            }
            _ => self.expr(node),
        }
    }

    fn assign_to(&mut self, lhs: Node<'_>, rhs: Ty, line: usize) -> Result<(), String> {
        let lhs = unwrap_element(lhs);
        if lhs.kind() == "identifier" {
            let name = self.text(lhs).trim().to_string();
            if name == "_" {
                return Ok(());
            }
            if let Some(binding) = self.lookup(&name) {
                if binding.is_const {
                    return Err(err(line, format!("cannot assign to constant {name}")));
                }
                if !assignable(&rhs, &binding.ty) {
                    return Err(err(
                        line,
                        format!("cannot use value as {name} in assignment"),
                    ));
                }
            }
            return Ok(());
        }
        match lhs.kind() {
            "parenthesized_expression" => {
                if let Some(inner) = named_children(lhs).into_iter().next() {
                    self.assign_to(inner, rhs, line)
                } else {
                    Ok(())
                }
            }
            "index_expression" => {
                let (target_ty, _) = self.index_eval_parts(lhs)?;
                if !assignable(&rhs, &target_ty) {
                    return Err(err(line, "cannot use value as index target type"));
                }
                Ok(())
            }
            "selector_expression" => {
                if let Some(operand) =
                    child_field(lhs, "operand").or_else(|| named_children(lhs).into_iter().next())
                {
                    let _ = self.expr(operand)?;
                }
                Ok(())
            }
            "unary_expression" => {
                let operand =
                    child_field(lhs, "operand").or_else(|| named_children(lhs).into_iter().last());
                let Some(operand) = operand else {
                    return Ok(());
                };
                let op = self.source[lhs.start_byte()..operand.start_byte()]
                    .trim()
                    .to_string();
                if op == "*" {
                    let ptr_ty = self.expr(operand)?;
                    match ptr_ty {
                        Ty::Pointer(inner) => {
                            if !assignable(&rhs, &inner) {
                                return Err(err(line, "cannot use value as pointer target type"));
                            }
                            Ok(())
                        }
                        Ty::Unknown | Ty::Interface => Ok(()),
                        _ => Err(err(line, "cannot assign through non-pointer")),
                    }
                } else {
                    Err(err(line, "invalid assignment target"))
                }
            }
            _ => Ok(()),
        }
    }

    fn check_inc_dec(&mut self, node: Node<'_>) -> Result<(), String> {
        let Some(operand) = named_children(node).into_iter().next() else {
            return Ok(());
        };
        let line = line_of(node);
        if operand.kind() == "identifier" {
            let name = self.text(operand).trim().to_string();
            if let Some(binding) = self.lookup(&name)
                && binding.is_const
            {
                return Err(err(line, format!("cannot assign to constant {name}")));
            }
        }
        let ty = self.expr(operand)?;
        if !numeric_or_unknown(&ty) {
            return Err(err(line, "invalid operand for increment/decrement"));
        }
        Ok(())
    }

    fn check_if(&mut self, node: Node<'_>) -> Result<(), String> {
        self.scopes.push(HashMap::new());
        let res = self.check_if_inner(node);
        self.scopes.pop();
        res
    }

    fn check_if_inner(&mut self, node: Node<'_>) -> Result<(), String> {
        if let Some(init) = child_field(node, "initializer") {
            self.check_statement(init)?;
        }
        if let Some(cond) = child_field(node, "condition") {
            let ty = self.expr(cond)?;
            if !bool_like(&ty) {
                return Err(err(line_of(cond), "non-boolean condition in if"));
            }
        }
        if let Some(cons) = child_field(node, "consequence") {
            self.check_statement(cons)?;
        }
        if let Some(alt) = child_field(node, "alternative") {
            self.check_statement(alt)?;
        }
        Ok(())
    }

    fn check_for(&mut self, node: Node<'_>) -> Result<(), String> {
        self.scopes.push(HashMap::new());
        let res = self.check_for_inner(node);
        self.scopes.pop();
        res
    }

    fn check_for_inner(&mut self, node: Node<'_>) -> Result<(), String> {
        for child in named_children(node) {
            match child.kind() {
                "for_clause" => {
                    if let Some(init) = child_field(child, "initializer") {
                        self.check_statement(init)?;
                    }
                    if let Some(cond) = child_field(child, "condition") {
                        let ty = self.expr(cond)?;
                        if !bool_like(&ty) {
                            return Err(err(line_of(cond), "non-boolean condition in for"));
                        }
                    }
                    if let Some(update) = child_field(child, "update") {
                        self.check_statement(update)?;
                    }
                }
                "range_clause" => self.check_range_clause(child)?,
                "block" => self.check_block(child)?,
                _ => {
                    let ty = self.expr(child)?;
                    if !bool_like(&ty) {
                        return Err(err(line_of(child), "non-boolean condition in for"));
                    }
                }
            }
        }
        Ok(())
    }

    fn check_range_clause(&mut self, node: Node<'_>) -> Result<(), String> {
        let right = child_field(node, "right").or_else(|| named_children(node).into_iter().last());
        let left = child_field(node, "left");
        let Some(right) = right else {
            return Ok(());
        };
        let right_ty = self.expr(right)?;
        let (key_ty, val_ty) = match right_ty {
            Ty::Slice(elem) | Ty::Array(elem) => (Ty::Int, *elem),
            Ty::String | Ty::UntypedString => (Ty::Int, Ty::Int),
            Ty::Map(k, v) => (*k, *v),
            Ty::Chan(elem) => (*elem, Ty::Unknown),
            Ty::Int | Ty::UntypedInt | Ty::UntypedRune => (Ty::Int, Ty::Unknown),
            Ty::Unknown | Ty::Interface => (Ty::Unknown, Ty::Unknown),
            _ => return Err(err(line_of(right), "cannot range over value")),
        };
        let Some(left) = left else {
            return Ok(());
        };
        let lhs = expr_list_nodes(left);
        let op_text = self.source[left.end_byte()..right.start_byte()]
            .trim()
            .to_string();
        let op = if op_text.contains(":=") { ":=" } else { "=" };
        for (i, lhs_node) in lhs.iter().enumerate() {
            let ty = if i == 0 {
                key_ty.clone()
            } else if i == 1 {
                val_ty.clone()
            } else {
                Ty::Unknown
            };
            if op == ":=" {
                let raw = unwrap_element(*lhs_node);
                if raw.kind() == "identifier" {
                    let name = self.text(raw).trim().to_string();
                    if name != "_" {
                        self.declare_var(&name, default_type(ty), false);
                    }
                }
            } else {
                let line = line_of(*lhs_node);
                self.assign_to(*lhs_node, ty, line)?;
            }
        }
        Ok(())
    }

    fn check_switch(&mut self, node: Node<'_>) -> Result<(), String> {
        if node.kind() == "switch_statement" {
            if let Some(inner) = named_children(node).into_iter().next() {
                return self.check_switch(inner);
            }
            return Ok(());
        }
        self.scopes.push(HashMap::new());
        let res = self.check_switch_inner(node);
        self.scopes.pop();
        res
    }

    fn check_switch_inner(&mut self, node: Node<'_>) -> Result<(), String> {
        if let Some(init) = child_field(node, "initializer") {
            self.check_statement(init)?;
        }
        if node.kind() == "type_switch_statement" {
            if let Some(alias) = child_field(node, "alias") {
                for n in expr_list_nodes(alias) {
                    let raw = unwrap_element(n);
                    if raw.kind() == "identifier" {
                        let name = self.text(raw).trim().to_string();
                        if name != "_" {
                            self.declare_var(&name, Ty::Unknown, false);
                        }
                    }
                }
            }
            if let Some(value) = child_field(node, "value") {
                let _ = self.expr(value)?;
            }
            for child in named_children(node) {
                if matches!(child.kind(), "type_case" | "default_case") {
                    self.scopes.push(HashMap::new());
                    let res = self.check_case_body(child);
                    self.scopes.pop();
                    res?;
                }
            }
            return Ok(());
        }

        let value_node = child_field(node, "value");
        let (tag_ty, implicit_bool) = if let Some(v) = value_node {
            (self.expr(v)?, false)
        } else {
            (Ty::Bool, true)
        };

        for child in named_children(node) {
            match child.kind() {
                "expression_case" => {
                    let val_node = child_field(child, "value").or_else(|| {
                        named_children(child)
                            .into_iter()
                            .find(|n| n.kind() == "expression_list")
                    });
                    if let Some(vn) = val_node {
                        for expr_node in expr_list_nodes(vn) {
                            let ct = self.expr(expr_node)?;
                            let ok = if implicit_bool {
                                bool_like(&ct)
                            } else {
                                assignable(&ct, &tag_ty) || assignable(&tag_ty, &ct)
                            };
                            if !ok {
                                return Err(err(line_of(expr_node), "case value has wrong type"));
                            }
                        }
                    }
                    self.scopes.push(HashMap::new());
                    let res = self.check_case_body(child);
                    self.scopes.pop();
                    res?;
                }
                "default_case" => {
                    self.scopes.push(HashMap::new());
                    let res = self.check_case_body(child);
                    self.scopes.pop();
                    res?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn check_case_body(&mut self, case_node: Node<'_>) -> Result<(), String> {
        for child in named_children(case_node) {
            if child.kind() == "statement_list" {
                self.check_statement_list(child)?;
            }
        }
        Ok(())
    }

    fn check_send(&mut self, node: Node<'_>) -> Result<(), String> {
        let channel =
            child_field(node, "channel").or_else(|| named_children(node).into_iter().next());
        let value = child_field(node, "value").or_else(|| named_children(node).into_iter().nth(1));
        let (Some(channel), Some(value)) = (channel, value) else {
            return Ok(());
        };
        let line = line_of(node);
        let chan_ty = self.expr(channel)?;
        let val_ty = self.expr(value)?;
        match chan_ty {
            Ty::Chan(elem) => {
                if !assignable(&val_ty, &elem) {
                    return Err(err(line, "cannot send value of wrong type"));
                }
                Ok(())
            }
            Ty::Unknown | Ty::Interface => Ok(()),
            _ => Err(err(line, "cannot send to non-channel")),
        }
    }

    fn check_return(&mut self, node: Node<'_>) -> Result<(), String> {
        let line = line_of(node);
        let Some(ctx) = self.fn_stack.last().cloned() else {
            return Ok(());
        };
        let expr_node = named_children(node)
            .into_iter()
            .find(|n| n.kind() == "expression_list")
            .or_else(|| {
                let kids = named_children(node);
                if kids.is_empty() {
                    None
                } else {
                    kids.into_iter().next()
                }
            });
        let exprs = expr_node.map(expr_list_nodes).unwrap_or_default();
        if exprs.is_empty() {
            if ctx.results.is_empty() || ctx.named {
                return Ok(());
            }
            return Err(err(line, "not enough return values"));
        }
        if ctx.results.is_empty() {
            return Err(err(line, "too many return values"));
        }
        if exprs.len() == 1 {
            let ty = self.expr(exprs[0])?;
            if let Ty::Tuple(ts) = ty {
                if ts.len() != ctx.results.len() {
                    return Err(err(line, "wrong number of return values"));
                }
                for (t, expected) in ts.iter().zip(&ctx.results) {
                    if !assignable(t, expected) {
                        return Err(err(line, "return value has wrong type"));
                    }
                }
                return Ok(());
            }
            if ctx.results.len() != 1 {
                return Err(err(line, "wrong number of return values"));
            }
            if !assignable(&ty, &ctx.results[0]) {
                return Err(err(line, "return value has wrong type"));
            }
            return Ok(());
        }
        if exprs.len() != ctx.results.len() {
            return Err(err(line, "wrong number of return values"));
        }
        for (expr, expected) in exprs.iter().zip(&ctx.results) {
            let ty = self.expr(*expr)?;
            if matches!(ty, Ty::Tuple(_)) {
                return Err(err(
                    line,
                    "multiple-value expression in single-value return",
                ));
            }
            if !assignable(&ty, expected) {
                return Err(err(line, "return value has wrong type"));
            }
        }
        Ok(())
    }

    fn expr(&mut self, node: Node<'_>) -> Result<Ty, String> {
        let node = unwrap_element(node);
        match node.kind() {
            "identifier" => {
                let name = self.text(node).trim().to_string();
                if name == "_" {
                    return Ok(Ty::Unknown);
                }
                if let Some(binding) = self.lookup(&name) {
                    Ok(binding.ty)
                } else if let Some(sig) = self.funcs.get(&name) {
                    Ok(Ty::Func(sig.clone()))
                } else {
                    Ok(Ty::Unknown)
                }
            }
            "int_literal" | "iota" => Ok(Ty::UntypedInt),
            "float_literal" => Ok(Ty::UntypedFloat),
            "imaginary_literal" => Ok(Ty::UntypedComplex),
            "rune_literal" => Ok(Ty::UntypedRune),
            "interpreted_string_literal" | "raw_string_literal" => Ok(Ty::UntypedString),
            "true" | "false" => Ok(Ty::UntypedBool),
            "nil" => Ok(Ty::UntypedNil),
            "parenthesized_expression" => {
                if let Some(inner) = named_children(node).into_iter().next() {
                    self.expr(inner)
                } else {
                    Ok(Ty::Unknown)
                }
            }
            "unary_expression" => self.eval_unary(node),
            "binary_expression" => self.eval_binary(node),
            "selector_expression" => {
                if let Some(operand) =
                    child_field(node, "operand").or_else(|| named_children(node).into_iter().next())
                {
                    let _ = self.expr(operand)?;
                }
                Ok(Ty::Unknown)
            }
            "index_expression" => {
                let (result, _) = self.index_eval_parts(node)?;
                Ok(result)
            }
            "slice_expression" => self.eval_slice(node),
            "call_expression" => self.eval_call(node),
            "type_conversion_expression" => {
                if let Some(operand) =
                    child_field(node, "operand").or_else(|| named_children(node).into_iter().last())
                {
                    let _ = self.expr(operand)?;
                }
                let ty =
                    child_field(node, "type").or_else(|| named_children(node).into_iter().next());
                Ok(ty.map(|n| self.parse_type(n)).unwrap_or(Ty::Unknown))
            }
            "type_assertion_expression" => {
                if let Some(operand) =
                    child_field(node, "operand").or_else(|| named_children(node).into_iter().next())
                {
                    let _ = self.expr(operand)?;
                }
                let ty = child_field(node, "type")
                    .map(|n| self.parse_type(n))
                    .unwrap_or(Ty::Unknown);
                Ok(ty)
            }
            "composite_literal" => self.eval_composite(node),
            "func_literal" => self.eval_func_literal(node),
            _ => Ok(Ty::Unknown),
        }
    }

    fn eval_unary(&mut self, node: Node<'_>) -> Result<Ty, String> {
        let operand =
            child_field(node, "operand").or_else(|| named_children(node).into_iter().last());
        let Some(operand) = operand else {
            return Ok(Ty::Unknown);
        };
        let op = self.source[node.start_byte()..operand.start_byte()]
            .trim()
            .to_string();
        let arg_ty = self.expr(operand)?;
        let line = line_of(node);
        match op.as_str() {
            "!" => {
                if bool_like(&arg_ty) {
                    Ok(Ty::Bool)
                } else {
                    Err(err(line, "invalid operand for !"))
                }
            }
            "-" | "+" => {
                if numeric_or_unknown(&arg_ty) {
                    Ok(arg_ty)
                } else {
                    Err(err(line, "invalid operand for unary +/-"))
                }
            }
            "^" => {
                if integer_like(&arg_ty) {
                    Ok(arg_ty)
                } else {
                    Err(err(line, "invalid operand for unary ^"))
                }
            }
            "*" => match arg_ty {
                Ty::Pointer(inner) => Ok(*inner),
                Ty::Unknown | Ty::Interface => Ok(Ty::Unknown),
                _ => Err(err(line, "invalid indirect of non-pointer")),
            },
            "&" => Ok(Ty::Pointer(Box::new(arg_ty))),
            "<-" => match arg_ty {
                Ty::Chan(inner) => Ok(*inner),
                Ty::Unknown | Ty::Interface => Ok(Ty::Unknown),
                _ => Err(err(line, "invalid receive from non-channel")),
            },
            _ => Ok(Ty::Unknown),
        }
    }

    fn eval_binary(&mut self, node: Node<'_>) -> Result<Ty, String> {
        let left = child_field(node, "left").or_else(|| named_children(node).into_iter().next());
        let right = child_field(node, "right").or_else(|| named_children(node).into_iter().nth(1));
        let (Some(left), Some(right)) = (left, right) else {
            return Ok(Ty::Unknown);
        };
        let op = self.source[left.end_byte()..right.start_byte()]
            .trim()
            .to_string();
        let lty = self.expr(left)?;
        let rty = self.expr(right)?;
        binary_ty(&op, &lty, &rty).map_err(|m| err(line_of(node), m))
    }

    fn index_eval_parts(&mut self, node: Node<'_>) -> Result<(Ty, Option<(Ty, Ty)>), String> {
        let operand =
            child_field(node, "operand").or_else(|| named_children(node).into_iter().next());
        let index = child_field(node, "index").or_else(|| named_children(node).into_iter().nth(1));
        let (Some(operand), Some(index)) = (operand, index) else {
            return Ok((Ty::Unknown, None));
        };
        let base_ty = self.expr(operand)?;
        let idx_ty = self.expr(index)?;
        let line = line_of(node);
        match base_ty {
            Ty::Slice(elem) | Ty::Array(elem) => {
                if !integer_like(&idx_ty) {
                    return Err(err(line, "invalid index type for slice/array"));
                }
                Ok((*elem, None))
            }
            Ty::Map(k, v) => {
                if !assignable(&idx_ty, &k) {
                    return Err(err(line, "invalid key type for map index"));
                }
                Ok(((*v).clone(), Some(((*v).clone(), Ty::Bool))))
            }
            Ty::String | Ty::UntypedString => {
                if !integer_like(&idx_ty) {
                    return Err(err(line, "invalid index type for string"));
                }
                Ok((Ty::Int, None))
            }
            Ty::Unknown | Ty::Interface => Ok((Ty::Unknown, Some((Ty::Unknown, Ty::Bool)))),
            Ty::Pointer(inner) => match *inner {
                Ty::Array(elem) => {
                    if !integer_like(&idx_ty) {
                        return Err(err(line, "invalid index type for array pointer"));
                    }
                    Ok((*elem, None))
                }
                _ => Err(err(line, "cannot index pointer to non-array")),
            },
            _ => Err(err(line, "cannot index value of non-indexable type")),
        }
    }

    fn eval_slice(&mut self, node: Node<'_>) -> Result<Ty, String> {
        let operand =
            child_field(node, "operand").or_else(|| named_children(node).into_iter().next());
        let Some(operand) = operand else {
            return Ok(Ty::Unknown);
        };
        let base_ty = self.expr(operand)?;
        for field in ["start", "end"] {
            if let Some(bound) = child_field(node, field) {
                let bt = self.expr(bound)?;
                if !integer_like(&bt) {
                    return Err(err(line_of(node), "slice bound must be integer"));
                }
            }
        }
        match base_ty {
            Ty::Slice(_) => Ok(base_ty),
            Ty::Array(elem) => Ok(Ty::Slice(elem)),
            Ty::String | Ty::UntypedString => Ok(base_ty),
            Ty::Unknown | Ty::Interface => Ok(Ty::Unknown),
            _ => Err(err(line_of(node), "cannot slice value of this type")),
        }
    }

    fn eval_composite(&mut self, node: Node<'_>) -> Result<Ty, String> {
        let type_node =
            child_field(node, "type").or_else(|| named_children(node).into_iter().next());
        let ty = type_node.map(|n| self.parse_type(n)).unwrap_or(Ty::Unknown);
        let body = child_field(node, "body").or_else(|| {
            named_children(node)
                .into_iter()
                .find(|n| n.kind() == "literal_value")
        });
        let Some(body) = body else {
            return Ok(ty);
        };
        let line = line_of(node);
        for elem in named_children(body) {
            if elem.kind() == "keyed_element" {
                let key_node = child_field(elem, "key")
                    .or_else(|| named_children(elem).into_iter().next())
                    .map(unwrap_element);
                let val_node = child_field(elem, "value")
                    .or_else(|| named_children(elem).into_iter().nth(1))
                    .map(unwrap_element);
                match &ty {
                    Ty::Map(k, v) => {
                        if let Some(kn) = key_node {
                            let kt = self.expr(kn)?;
                            if !assignable(&kt, k) {
                                return Err(err(line, "map key has wrong type"));
                            }
                        }
                        if let Some(vn) = val_node {
                            let vt = self.expr(vn)?;
                            if !assignable(&vt, v) {
                                return Err(err(line, "map value has wrong type"));
                            }
                        }
                    }
                    Ty::Slice(elem_ty) | Ty::Array(elem_ty) => {
                        if let Some(kn) = key_node {
                            let kt = self.expr(kn)?;
                            if !integer_like(&kt) {
                                return Err(err(line, "composite literal index must be integer"));
                            }
                        }
                        if let Some(vn) = val_node {
                            let vt = self.expr(vn)?;
                            if !assignable(&vt, elem_ty) {
                                return Err(err(line, "composite literal element has wrong type"));
                            }
                        }
                    }
                    _ => {
                        if let Some(vn) = val_node {
                            let _ = self.expr(vn)?;
                        }
                    }
                }
            } else {
                let inner = unwrap_element(elem);
                let vt = self.expr(inner)?;
                match &ty {
                    Ty::Slice(elem_ty) | Ty::Array(elem_ty) if !assignable(&vt, elem_ty) => {
                        return Err(err(line, "composite literal element has wrong type"));
                    }
                    _ => {}
                }
            }
        }
        Ok(ty)
    }

    fn eval_func_literal(&mut self, node: Node<'_>) -> Result<Ty, String> {
        let params_node = child_field(node, "parameters").or_else(|| {
            named_children(node)
                .into_iter()
                .find(|n| n.kind() == "parameter_list")
        });
        let result_node = child_field(node, "result");
        let parsed = self.parse_signature(params_node, result_node);
        if let Some(body) = child_field(node, "body").or_else(|| {
            named_children(node)
                .into_iter()
                .find(|n| n.kind() == "block")
        }) {
            self.scopes.push(HashMap::new());
            for (name, ty) in &parsed.param_bindings {
                if name != "_" {
                    self.declare_var(name, ty.clone(), false);
                }
            }
            for (name, ty) in &parsed.result_bindings {
                if name != "_" {
                    self.declare_var(name, ty.clone(), false);
                }
            }
            self.fn_stack.push(FnCtx {
                results: parsed.sig.results.clone(),
                named: parsed.named_results,
            });
            let res = self.check_block(body);
            self.fn_stack.pop();
            self.scopes.pop();
            res?;
        }
        Ok(Ty::Func(parsed.sig))
    }

    fn check_unknown_args(&mut self, args: &[ArgNode<'_>]) -> Result<(), String> {
        for arg in args {
            let _ = self.expr(arg.node)?;
        }
        Ok(())
    }

    fn eval_call(&mut self, node: Node<'_>) -> Result<Ty, String> {
        let func_node =
            child_field(node, "function").or_else(|| named_children(node).into_iter().next());
        let args_node = child_field(node, "arguments").or_else(|| {
            named_children(node)
                .into_iter()
                .find(|n| n.kind() == "argument_list")
        });
        let args = args_node
            .map(|n| collect_args(n, self.source))
            .unwrap_or_default();
        let Some(func_node) = func_node else {
            return Ok(Ty::Unknown);
        };
        let line = line_of(node);

        if func_node.kind() == "identifier" {
            let name = self.text(func_node).trim().to_string();
            if let Some(binding) = self.lookup(&name) {
                return match binding.ty {
                    Ty::Func(sig) => self.call_user(&sig, &args, line),
                    Ty::Unknown | Ty::Interface => {
                        self.check_unknown_args(&args)?;
                        Ok(Ty::Unknown)
                    }
                    _ => Err(err(line, "cannot call non-function")),
                };
            }
            if let Some(sig) = self.funcs.get(&name).cloned() {
                return self.call_user(&sig, &args, line);
            }
            if is_builtin(&name) {
                return self.call_builtin(&name, &args, line);
            }
            if let Some(ty) = self.type_name_type(&name) {
                return self.call_conversion(ty, &args, line);
            }
            self.check_unknown_args(&args)?;
            return Ok(Ty::Unknown);
        }

        if func_node.kind() == "selector_expression" {
            if let Some(operand) = child_field(func_node, "operand")
                .or_else(|| named_children(func_node).into_iter().next())
            {
                let _ = self.expr(operand)?;
            }
            self.check_unknown_args(&args)?;
            return Ok(Ty::Unknown);
        }

        if is_type_node_kind(func_node.kind()) {
            let ty = self.parse_type(func_node);
            return self.call_conversion(ty, &args, line);
        }

        if func_node.kind() == "generic_type" {
            let base = child_field(func_node, "type")
                .or_else(|| named_children(func_node).into_iter().next());
            if let Some(base) = base {
                let name = self.text(base).trim().to_string();
                if let Some(sig) = self.funcs.get(&name).cloned() {
                    return self.call_user(&sig, &args, line);
                }
            }
            self.check_unknown_args(&args)?;
            return Ok(Ty::Unknown);
        }

        let fn_ty = self.expr(func_node)?;
        match fn_ty {
            Ty::Func(sig) => self.call_user(&sig, &args, line),
            Ty::Unknown | Ty::Interface => {
                self.check_unknown_args(&args)?;
                Ok(Ty::Unknown)
            }
            _ => Err(err(line, "cannot call non-function")),
        }
    }

    fn call_conversion(&mut self, ty: Ty, args: &[ArgNode<'_>], line: usize) -> Result<Ty, String> {
        if args.len() != 1 || args[0].spread {
            return Err(err(line, "conversion requires exactly one argument"));
        }
        let arg_ty = self.expr(args[0].node)?;
        if matches!(arg_ty, Ty::Tuple(_)) {
            return Err(err(line, "multiple-value expression in conversion"));
        }
        Ok(ty)
    }

    fn call_user(&mut self, sig: &FuncTy, args: &[ArgNode<'_>], line: usize) -> Result<Ty, String> {
        let mut evaluated = Vec::new();
        for arg in args {
            let ty = self.expr(arg.node)?;
            evaluated.push(ArgTy {
                ty,
                spread: arg.spread,
            });
        }
        let mut vals: Vec<(Ty, bool)> = Vec::new();
        let mut expanded_tuple = false;
        if evaluated.len() == 1
            && !evaluated[0].spread
            && let Ty::Tuple(ts) = &evaluated[0].ty
        {
            expanded_tuple = true;
            for t in ts {
                vals.push((t.clone(), false));
            }
        }
        if !expanded_tuple {
            for a in evaluated {
                if matches!(a.ty, Ty::Tuple(_)) {
                    return Err(err(
                        line,
                        "multiple-value expression in single-value context",
                    ));
                }
                vals.push((a.ty, a.spread));
            }
        }

        let has_spread = vals.iter().any(|(_, s)| *s);
        if has_spread {
            let last = vals.len() - 1;
            if !vals[last].1 || vals[..last].iter().any(|(_, s)| *s) {
                return Err(err(line, "invalid variadic argument placement"));
            }
            let Some(var_elem) = &sig.variadic else {
                return Err(err(line, "cannot use ... with non-variadic function"));
            };
            if last != sig.params.len() {
                return Err(err(line, "wrong number of arguments"));
            }
            for (i, param) in sig.params.iter().enumerate() {
                if !assignable(&vals[i].0, param) {
                    return Err(err(line, "argument has wrong type"));
                }
            }
            match &vals[last].0 {
                Ty::Slice(inner) => {
                    if !assignable(inner, var_elem) {
                        return Err(err(line, "variadic argument has wrong element type"));
                    }
                }
                Ty::Unknown | Ty::Interface => {}
                _ => return Err(err(line, "spread argument must be a slice")),
            }
            return Ok(Self::call_result(sig));
        }

        if let Some(var_elem) = &sig.variadic {
            if vals.len() < sig.params.len() {
                return Err(err(line, "not enough arguments"));
            }
            for (i, param) in sig.params.iter().enumerate() {
                if !assignable(&vals[i].0, param) {
                    return Err(err(line, "argument has wrong type"));
                }
            }
            for (ty, _) in vals.iter().skip(sig.params.len()) {
                if !assignable(ty, var_elem) {
                    return Err(err(line, "variadic argument has wrong type"));
                }
            }
        } else {
            if vals.len() != sig.params.len() {
                return Err(err(line, "wrong number of arguments"));
            }
            for ((ty, _), param) in vals.iter().zip(&sig.params) {
                if !assignable(ty, param) {
                    return Err(err(line, "argument has wrong type"));
                }
            }
        }
        Ok(Self::call_result(sig))
    }

    fn call_result(sig: &FuncTy) -> Ty {
        match sig.results.len() {
            0 => Ty::Unknown,
            1 => sig.results[0].clone(),
            _ => Ty::Tuple(sig.results.clone()),
        }
    }

    fn call_builtin(
        &mut self,
        name: &str,
        args: &[ArgNode<'_>],
        line: usize,
    ) -> Result<Ty, String> {
        let mut tys = Vec::new();
        for arg in args {
            tys.push(self.expr(arg.node)?);
        }
        match name {
            "len" => {
                if args.len() != 1 || args[0].spread {
                    return Err(err(line, "len expects one argument"));
                }
                if matches!(
                    tys[0],
                    Ty::String
                        | Ty::UntypedString
                        | Ty::Slice(_)
                        | Ty::Array(_)
                        | Ty::Map(_, _)
                        | Ty::Chan(_)
                        | Ty::Unknown
                        | Ty::Interface
                ) {
                    Ok(Ty::Int)
                } else {
                    Err(err(line, "invalid argument to len"))
                }
            }
            "cap" => {
                if args.len() != 1 || args[0].spread {
                    return Err(err(line, "cap expects one argument"));
                }
                if matches!(
                    tys[0],
                    Ty::Slice(_) | Ty::Array(_) | Ty::Chan(_) | Ty::Unknown | Ty::Interface
                ) {
                    Ok(Ty::Int)
                } else {
                    Err(err(line, "invalid argument to cap"))
                }
            }
            "append" => {
                if args.len() < 2 || args[0].spread {
                    return Err(err(line, "append expects a slice and values"));
                }
                let first_ty = tys[0].clone();
                let elem = match &first_ty {
                    Ty::Slice(elem) => (**elem).clone(),
                    Ty::Unknown | Ty::Interface => Ty::Unknown,
                    _ => return Err(err(line, "first argument to append must be a slice")),
                };
                for i in 1..args.len() {
                    if args[i].spread {
                        if i != args.len() - 1 {
                            return Err(err(line, "spread argument must be last"));
                        }
                        match &tys[i] {
                            Ty::Slice(inner) => {
                                if !assignable(inner, &elem) {
                                    return Err(err(line, "append element has wrong type"));
                                }
                            }
                            Ty::String | Ty::UntypedString if matches!(elem, Ty::Int) => {}
                            Ty::Unknown | Ty::Interface => {}
                            _ => {
                                return Err(err(
                                    line,
                                    "cannot append spread argument of this type",
                                ));
                            }
                        }
                    } else if !assignable(&tys[i], &elem) {
                        return Err(err(line, "append element has wrong type"));
                    }
                }
                match first_ty {
                    Ty::Slice(_) => Ok(first_ty),
                    _ => Ok(Ty::Unknown),
                }
            }
            "delete" => {
                if args.len() != 2 || args[0].spread || args[1].spread {
                    return Err(err(line, "delete expects two arguments"));
                }
                match &tys[0] {
                    Ty::Map(k, _) => {
                        if !assignable(&tys[1], k) {
                            return Err(err(line, "delete key has wrong type"));
                        }
                        Ok(Ty::Unknown)
                    }
                    Ty::Unknown | Ty::Interface => Ok(Ty::Unknown),
                    _ => Err(err(line, "first argument to delete must be a map")),
                }
            }
            "copy" => {
                if args.len() != 2 || args[0].spread || args[1].spread {
                    return Err(err(line, "copy expects two arguments"));
                }
                match (&tys[0], &tys[1]) {
                    (Ty::Slice(a), Ty::Slice(b)) => {
                        if !assignable(a, b) && !assignable(b, a) {
                            return Err(err(line, "copy slices have incompatible element types"));
                        }
                        Ok(Ty::Int)
                    }
                    (Ty::Slice(_), Ty::String | Ty::UntypedString)
                    | (Ty::Unknown | Ty::Interface, _)
                    | (_, Ty::Unknown | Ty::Interface) => Ok(Ty::Int),
                    _ => Err(err(line, "copy expects slice arguments")),
                }
            }
            "make" => {
                if args.is_empty() || args[0].spread {
                    return Err(err(line, "make expects a type argument"));
                }
                let made = self.parse_type(args[0].node);
                match &made {
                    Ty::Slice(_) => {
                        if args.len() != 2 && args.len() != 3 {
                            return Err(err(
                                line,
                                "make slice expects length and optional capacity",
                            ));
                        }
                        for a in args.iter().skip(1) {
                            if a.spread {
                                return Err(err(line, "unexpected spread in make"));
                            }
                        }
                        if !integer_like(&tys[1]) {
                            return Err(err(line, "make length must be integer"));
                        }
                        if args.len() == 3 && !integer_like(&tys[2]) {
                            return Err(err(line, "make capacity must be integer"));
                        }
                        Ok(made)
                    }
                    Ty::Chan(_) => {
                        if args.len() > 2 {
                            return Err(err(line, "make channel expects optional size"));
                        }
                        if args.len() == 2 && (args[1].spread || !integer_like(&tys[1])) {
                            return Err(err(line, "make channel size must be integer"));
                        }
                        Ok(made)
                    }
                    Ty::Map(_, _) => {
                        if args.len() > 2 {
                            return Err(err(line, "make map expects optional size"));
                        }
                        if args.len() == 2 && (args[1].spread || !integer_like(&tys[1])) {
                            return Err(err(line, "make map size must be integer"));
                        }
                        Ok(made)
                    }
                    Ty::Unknown | Ty::Interface => Ok(Ty::Unknown),
                    _ => Err(err(line, "invalid type argument to make")),
                }
            }
            "new" => {
                if args.len() != 1 || args[0].spread {
                    return Err(err(line, "new expects one type argument"));
                }
                let inner = self.parse_type(args[0].node);
                Ok(Ty::Pointer(Box::new(inner)))
            }
            "close" => {
                if args.len() != 1 || args[0].spread {
                    return Err(err(line, "close expects one argument"));
                }
                if matches!(tys[0], Ty::Chan(_) | Ty::Unknown | Ty::Interface) {
                    Ok(Ty::Unknown)
                } else {
                    Err(err(line, "close expects a channel"))
                }
            }
            "panic" => {
                if args.len() != 1 || args[0].spread {
                    return Err(err(line, "panic expects one argument"));
                }
                Ok(Ty::Unknown)
            }
            "recover" => {
                if !args.is_empty() {
                    return Err(err(line, "recover expects no arguments"));
                }
                Ok(Ty::Unknown)
            }
            "print" | "println" => Ok(Ty::Unknown),
            "min" | "max" => {
                if args.is_empty() {
                    return Err(err(line, "min/max expects at least one argument"));
                }
                Ok(Ty::Unknown)
            }
            "real" | "imag" => {
                if args.len() != 1 || args[0].spread {
                    return Err(err(line, "real/imag expects one argument"));
                }
                if !numeric_or_unknown(&tys[0]) {
                    return Err(err(line, "real/imag expects numeric argument"));
                }
                Ok(Ty::Unknown)
            }
            "complex" => {
                if args.len() != 2 || args[0].spread || args[1].spread {
                    return Err(err(line, "complex expects two arguments"));
                }
                if !numeric_or_unknown(&tys[0]) || !numeric_or_unknown(&tys[1]) {
                    return Err(err(line, "complex expects numeric arguments"));
                }
                Ok(Ty::Complex)
            }
            "clear" => {
                if args.len() != 1 || args[0].spread {
                    return Err(err(line, "clear expects one argument"));
                }
                Ok(Ty::Unknown)
            }
            _ => Ok(Ty::Unknown),
        }
    }
}

struct FuncDeclSig<'a> {
    sig: ParsedSig,
    body: Node<'a>,
}

#[cfg(test)]
mod tests {
    use super::check;

    fn check_src(src: &str) -> Result<(), String> {
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&tree_sitter_go::LANGUAGE.into())
            .unwrap();
        let tree = parser.parse(src, None).unwrap();
        check(tree.root_node(), src)
    }

    fn ok(body: &str) {
        let src = format!("package main\n{body}");
        if let Err(e) = check_src(&src) {
            panic!("expected valid program, got: {e}\n{src}");
        }
    }

    fn bad(body: &str, needle: &str) {
        let src = format!("package main\n{body}");
        let line = src
            .lines()
            .position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("needle {needle:?} not found in:\n{src}"))
            + 1;
        match check_src(&src) {
            Ok(()) => panic!("expected error at line {line} ({needle:?}), got Ok\n{src}"),
            Err(e) => assert!(
                e.starts_with(&format!("line {line}:")),
                "expected error at line {line} ({needle:?}), got: {e}\n{src}"
            ),
        }
    }

    #[test]
    fn valid_untyped_numeric_promotions() {
        ok(r#"func main() {
    var f float64 = 1
    var i int = 2
    _ = f + 2.5
    _ = i + 1
    _ = 1 + 2.5
    _ = 1 < 2.5
    const c = 10
    var f2 float64 = c
    _ = f2 / 2
    _ = i << 2
    _ = ^i
    _ = 1 == 1.0
    _ = f / 3
    var b byte = 'a'
    _ = b + 1
}"#);
    }

    #[test]
    fn valid_conditions_and_control_flow() {
        ok(r#"func main() {
    b := true
    if b { }
    if x := 1; x > 0 { } else if b { } else { }
    for b { break }
    for i := 0; i < 3; i++ { _ = i }
    for { break }
    for i, s := range []string{"a"} { _ = i; _ = s }
    for i := range 10 { _ = i }
    m := map[string]int{"a": 1}
    if v, ok := m["a"]; ok { _ = v }
    switch x := 2; x { case 1, 2: _ = x; default: }
    switch { case b: }
    var y any = 1
    switch v := y.(type) { case int: _ = v; case string: _ = v }
    select { default: }
}"#);
    }

    #[test]
    fn valid_functions_and_calls() {
        ok(r#"func add(a, b int) int { return a + b }
func pair() (int, string) { return 1, "a" }
func named() (n int, err error) { n = 1; return }
func vari(a int, xs ...string) { _ = xs; var ys []string = xs; _ = ys }
func takePair(a int, b string) { }
func apply(f func(int) int, x int) int { return f(x) }
func main() {
    _ = add(1, 2)
    _ = add(1+2, int(3.5))
    a, b := pair()
    _ = a
    _ = b
    takePair(pair())
    named()
    vari(1)
    vari(1, "a", "b")
    xs := []string{"a"}
    vari(1, xs...)
    _ = apply(func(x int) int { return x * 2 }, 3)
    f := func(x int) string { return "v" }
    var s string = f(1)
    _ = s
}"#);
    }

    #[test]
    fn valid_tuples_and_multi_assignment() {
        ok(r#"func pair() (int, string) { return 1, "a" }
func forward() (int, string) { return pair() }
func main() {
    x, y := 1, 2
    x, y = y, x
    p, q := pair()
    _ = p
    _ = q
    p, q = pair()
    p, q = forward()
    m := map[string]int{"k": 3}
    v, ok := m["k"]
    _ = v
    _ = ok
    var i any = "s"
    s, ok2 := i.(string)
    _ = s
    _ = ok2
    ch := make(chan int, 1)
    ch <- 4
    r, ok3 := <-ch
    _ = r
    _ = ok3
    var v1, v2 int = 1, 2
    _ = v1
    _ = v2
    var u, w = 1, "s"
    _ = u
    _ = w
    forward()
}"#);
    }

    #[test]
    fn valid_scopes_shadowing_and_closures() {
        ok(r#"var pkg string = "p"
const PC = 1
func main() {
    x := 1
    {
        x := "inner"
        var s string = x
        _ = s
    }
    var i int = x
    _ = i
    PC := "shadow"
    PC = "changed"
    _ = PC
    const local = 5
    {
        local := "shadow"
        local = "ok"
        _ = local
    }
    _ = local
    n := 0
    inc := func() { n++ }
    inc()
    n = 2
    f := func(a int) int {
        if a > 0 {
            b := a
            return b
        }
        return 0
    }
    _ = f(3)
    pkg = "changed"
    _ = pkg
}"#);
    }

    #[test]
    fn valid_builtins_collections_pointers_and_channels() {
        ok(r#"func main() {
    xs := []int{1, 2, 3}
    ys := make([]int, 0, 4)
    ys = append(ys, 4)
    ys = append(ys, xs...)
    _ = len(xs)
    _ = cap(xs)
    m := map[string]int{"a": 1}
    m["b"] = 2
    delete(m, "a")
    _ = copy(xs, ys)
    b := []byte("hi")
    b = append(b, "abc"...)
    s := string(b)
    _ = s[0]
    _ = s[1:2]
    var p *int = new(int)
    p = &xs[0]
    *p = 5
    _ = *p
    ch := make(chan int, 1)
    ch <- 1
    close(ch)
    defer println("done")
    go func() { _ = len(xs) }()
    _ = min(1, 2)
    _ = max(1.5, 2.5)
    _ = real(1+2i)
    _ = imag(1+2i)
}"#);
    }

    #[test]
    fn valid_types_structs_methods_and_generics() {
        ok(r#"type Point struct { X, Y int }
type MyInt int
type Ints []int
type Fn func(int) string
func id[T any](x T) T { return x }
func (p *Point) Move(dx int) int { p.X = dx; return p.X }
func main() {
    p := Point{X: 1, Y: 2}
    _ = p.X
    p.X = 3
    var mp MyInt = 4
    _ = mp
    var arr [2]string
    arr[0] = "a"
    _ = arr[1]
    var pt *Point = &Point{}
    _ = pt
    var g Fn = func(x int) string { return "x" }
    _ = g(1)
    var v int = id(1)
    _ = v
    var s string = id("s")
    _ = s
    _ = id[int](2)
    var xs Ints = []int{1, 2}
    _ = xs
    var iface interface{} = 5
    iface = "s"
    _ = iface
}"#);
    }

    #[test]
    fn valid_errors_defer_recover_and_imports() {
        let src = r#"package main
import "fmt"
func testError() error { return nil }
func main() {
    var err error = testError()
    if err != nil { }
    var e2 error = nil
    _ = e2
    defer func() { if r := recover(); r != nil { _ = r } }()
    L:
    for i := 0; i < 2; i++ {
        switch i {
        case 0: continue L
        case 1: break L
        }
    }
    fmt.Println("ok")
}"#;
        if let Err(e) = check_src(src) {
            panic!("expected valid program, got: {e}");
        }
    }

    #[test]
    fn valid_unknown_and_duplicate_names_are_left_to_compiler() {
        ok(r#"func main() {
    undefined(1, "x", true)
    y := undefined()
    y = 1
    y = "s"
    z := 1
    z := 2
    _ = z
    _ = y
    u := unknown
    _ = u + 1
    _ = u && true
    _ = u(1)
    if u && true { }
    fmt.Println("tolerated")
}"#);
    }

    #[test]
    fn invalid_mixed_operations() {
        let cases = [
            ("func main() { _ = \"a\" + 1 }", "\"a\" + 1"),
            ("func main() { _ = true + 1 }", "true + 1"),
            ("func main() { _ = 1 - \"a\" }", "1 - \"a\""),
            ("func main() { _ = \"a\" * 2 }", "\"a\" * 2"),
            ("func main() { _ = true && 1 }", "true && 1"),
            ("func main() { _ = 1 || false }", "1 || false"),
            ("func main() { _ = \"a\" == 1 }", "\"a\" == 1"),
            ("func main() { _ = 1 < \"a\" }", "1 < \"a\""),
            ("func main() { _ = !1 }", "!1"),
            ("func main() { _ = -\"a\" }", "-\"a\""),
            ("func main() { b := true; _ = b + 1 }", "b + 1"),
            ("func main() { var b bool; _ = b && 1 }", "b && 1"),
            ("func main() { i := 1; var f float64; _ = i + f }", "i + f"),
            ("func main() { var i int; var f float64; i = f }", "i = f"),
        ];
        for (body, needle) in cases {
            bad(body, needle);
        }
    }

    #[test]
    fn invalid_conditions_and_switch_cases() {
        let cases = [
            ("func main() { if 1 { } }", "if 1"),
            ("func main() { if \"x\" { } }", "if \"x\""),
            ("func main() { for 1 { break } }", "for 1"),
            ("func main() { for i := 0; i; i++ { } }", "i; i++"),
            ("func main() { if x := 1; x { } }", "x { }"),
            (
                "func main() { x := 1; switch x { case \"a\": } }",
                "case \"a\"",
            ),
            ("func main() { switch { case 1: } }", "case 1"),
        ];
        for (body, needle) in cases {
            bad(body, needle);
        }
    }

    #[test]
    fn invalid_assignments() {
        let cases = [
            (
                "func main() {\n    var x int = \"s\"\n}",
                "var x int = \"s\"",
            ),
            ("func main() {\n    var b bool = 1\n}", "var b bool = 1"),
            (
                "func main() {\n    var s string = true\n}",
                "var s string = true",
            ),
            ("func main() {\n    var p *int = 1\n}", "var p *int = 1"),
            ("func main() {\n    var i int = nil\n}", "var i int = nil"),
            ("func main() {\n    x := 1\n    x = \"s\"\n}", "x = \"s\""),
            (
                "func main() {\n    var xs []int\n    xs = []string{}\n}",
                "xs = []string{}",
            ),
            (
                "func main() {\n    var m map[string]int\n    m = map[int]int{}\n}",
                "m = map[int]int{}",
            ),
            (
                "func main() {\n    var a, b int = 1, \"s\"\n}",
                "var a, b int = 1, \"s\"",
            ),
            (
                "func main() {\n    var x int\n    x += \"s\"\n}",
                "x += \"s\"",
            ),
            ("func main() {\n    s := \"a\"\n    s++\n}", "s++"),
            (
                "func main() {\n    x := 1\n    if true {\n        x = \"s\"\n    }\n}",
                "x = \"s\"",
            ),
        ];
        for (body, needle) in cases {
            bad(body, needle);
        }
    }

    #[test]
    fn invalid_non_function_calls() {
        let cases = [
            ("func main() {\n    x := 1\n    x()\n}", "x()"),
            ("func main() {\n    s := \"x\"\n    s(1)\n}", "s(1)"),
            ("func main() { true() }", "true()"),
            ("func main() { nil() }", "nil()"),
            ("func main() {\n    x := 1\n    (x)()\n}", "(x)()"),
            ("func main() {\n    var b bool\n    b()\n}", "b()"),
        ];
        for (body, needle) in cases {
            bad(body, needle);
        }
    }

    #[test]
    fn invalid_constant_reassignment() {
        let cases = [
            ("const C = 1\nfunc main() {\n    C = 2\n}", "C = 2"),
            ("func main() {\n    const x = 1\n    x = 2\n}", "x = 2"),
            ("func main() {\n    const x = 1\n    x += 1\n}", "x += 1"),
            ("func main() {\n    const x = 1\n    x++\n}", "x++"),
            (
                "func main() {\n    const x = 1\n    {\n        x = 2\n    }\n}",
                "x = 2",
            ),
            ("func main() {\n    const x = 1\n    x--\n}", "x--"),
        ];
        for (body, needle) in cases {
            bad(body, needle);
        }
    }

    #[test]
    fn invalid_call_arguments_and_arity() {
        let prelude = r#"func add(a, b int) int { return a + b }
func pair() (int, string) { return 1, "a" }
func sum(xs ...int) int { return len(xs) }
func one(a int) { }
func main() {
"#;
        let cases = [
            ("    add(1)\n", "add(1)"),
            ("    add(1, 2, 3)\n", "add(1, 2, 3)"),
            ("    add(1, \"2\")\n", "add(1, \"2\")"),
            ("    one(\"x\")\n", "one(\"x\")"),
            ("    one(1, 2)\n", "one(1, 2)"),
            ("    sum(\"a\")\n", "sum(\"a\")"),
            ("    xs := []string{\"a\"}\n    sum(xs...)\n", "sum(xs...)"),
            ("    pair(\"x\")\n", "pair(\"x\")"),
            ("    add(pair())\n", "add(pair())"),
            ("    var xs []int\n    one(xs...)\n", "one(xs...)"),
        ];
        for (stmt, needle) in cases {
            let body = format!("{prelude}{stmt}}}");
            bad(&body, needle);
        }
    }

    #[test]
    fn invalid_returns() {
        let cases = [
            ("func f() int {\n    return \"s\"\n}", "return \"s\""),
            ("func f() int {\n    return\n}", "return"),
            ("func f() int {\n    return 1, 2\n}", "return 1, 2"),
            ("func f() {\n    return 1\n}", "return 1"),
            ("func f() (int, string) {\n    return 1\n}", "return 1"),
            (
                "func f() (int, string) {\n    return 1, 2\n}",
                "return 1, 2",
            ),
            (
                "func p() (int, int) { return 1, 2 }\nfunc f() (int, string) {\n    return p()\n}",
                "return p()",
            ),
            (
                "func main() {\n    f := func() string { return 1 }\n    _ = f\n}",
                "return 1",
            ),
            (
                "func main() {\n    f := func() int { return }\n    _ = f\n}",
                "return }",
            ),
        ];
        for (body, needle) in cases {
            bad(body, needle);
        }
    }

    #[test]
    fn invalid_tuple_arity() {
        let prelude = r#"func pair() (int, string) { return 1, "a" }
func main() {
"#;
        let cases = [
            ("    a := pair()\n    _ = a\n", "a := pair()"),
            ("    a, b, c := pair()\n", "a, b, c := pair()"),
            ("    a, b := 1\n", "a, b := 1"),
            ("    a := 1, 2\n", "a := 1, 2"),
            ("    a, b := pair(), 1\n", "a, b := pair(), 1"),
            ("    _ = pair()\n", "_ = pair()"),
            ("    var a, b = 1\n", "var a, b = 1"),
            ("    x := 1\n    x = pair()\n", "x = pair()"),
            ("    var a, b int = 1\n", "var a, b int = 1"),
        ];
        for (stmt, needle) in cases {
            let body = format!("{prelude}{stmt}}}");
            bad(&body, needle);
        }
    }

    #[test]
    fn invalid_collections_indexing_pointers_and_channels() {
        let cases = [
            (
                "func main() {\n    xs := []int{1, \"a\"}\n    _ = xs\n}",
                "[]int{1, \"a\"}",
            ),
            (
                "func main() {\n    m := map[string]int{\"a\": \"b\"}\n    _ = m\n}",
                "map[string]int{\"a\": \"b\"}",
            ),
            ("func main() {\n    x := 1\n    _ = x[0]\n}", "x[0]"),
            (
                "func main() {\n    xs := []int{1}\n    _ = xs[\"a\"]\n}",
                "xs[\"a\"]",
            ),
            (
                "func main() {\n    m := map[string]int{}\n    _ = m[1]\n}",
                "m[1]",
            ),
            ("func main() {\n    x := 1\n    _ = x[0:1]\n}", "x[0:1]"),
            (
                "func main() {\n    var xs []int\n    xs[0] = \"a\"\n}",
                "xs[0] = \"a\"",
            ),
            (
                "func main() {\n    m := map[string]int{}\n    m[\"a\"] = \"b\"\n}",
                "m[\"a\"] = \"b\"",
            ),
            (
                "func main() {\n    var p *int = new(int)\n    *p = \"s\"\n}",
                "*p = \"s\"",
            ),
            ("func main() {\n    x := 1\n    _ = *x\n}", "_ = *x"),
            ("func main() {\n    x := 1\n    _ = <-x\n}", "_ = <-x"),
            (
                "func main() {\n    ch := make(chan int, 1)\n    ch <- \"s\"\n}",
                "ch <- \"s\"",
            ),
            (
                "func main() {\n    var p *string = new(int)\n    _ = p\n}",
                "var p *string = new(int)",
            ),
        ];
        for (body, needle) in cases {
            bad(body, needle);
        }
    }

    #[test]
    fn invalid_builtins() {
        let cases = [
            ("func main() { _ = len(1) }", "len(1)"),
            ("func main() { _ = cap(\"s\") }", "cap(\"s\")"),
            ("func main() { _ = append(1, 2) }", "append(1, 2)"),
            (
                "func main() { _ = append([]int{1}, \"a\") }",
                "append([]int{1}, \"a\")",
            ),
            ("func main() { delete([]int{1}, 1) }", "delete([]int{1}, 1)"),
            (
                "func main() { _ = make([]int, \"x\") }",
                "make([]int, \"x\")",
            ),
            ("func main() { _ = int() }", "int()"),
            ("func main() { _ = int(1, 2) }", "int(1, 2)"),
            (
                "func main() {\n    ch := make(chan int, 1)\n    close(1)\n}",
                "close(1)",
            ),
        ];
        for (body, needle) in cases {
            bad(body, needle);
        }
    }

    #[test]
    fn invalid_range_variable_type() {
        bad(
            "func main() {\n    for i := range []string{\"a\"} {\n        var s string = i\n        _ = s\n    }\n}",
            "var s string = i",
        );
    }

    #[test]
    fn valid_untyped_string_index_slice_len_and_range() {
        ok(r#"const prog = "abc"
func main() {
    _ = prog[0]
    _ = prog[1:]
    _ = prog[0:2]
    _ = len(prog)
    for i, c := range prog {
        _ = i
        _ = c
    }
    _ = "abc"[1]
    _ = "abc"[1:3]
    _ = len("abc")
    for range "abc" {
    }
}"#);
    }

    #[test]
    fn valid_range_over_integer_literals() {
        ok(r#"const n = 4
func main() {
    for i := range 3 {
        _ = i
    }
    for range 3 {
    }
    for i := range n {
        _ = i
    }
}"#);
    }
}
