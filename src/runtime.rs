use crate::ir::{Function, Instr, Literal, Program};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

const MAX_STEPS: u64 = 5_000_000;
const MAX_DEPTH: usize = 64;
const MAX_ALLOC: usize = 10_000_000;

/// Execute a compiled rgo program and return its combined textual output.
///
/// Runtime panics, invalid bytecode and resource limits are reported as
/// ordinary `Err` values so callers never have to deal with host panics.
pub fn run(program: &Program) -> Result<String, String> {
    if !program.functions.contains_key("main") {
        return Err("missing main function".to_string());
    }
    let mut vm = Vm::new(program);
    match vm.run_all() {
        Ok(()) => Ok(vm.output),
        Err(Signal::Exit(code)) => {
            if code == 0 {
                Ok(vm.output)
            } else {
                Err(format!("exit status {code}"))
            }
        }
        Err(Signal::Panic(v)) => Err(format!("panic: {}", format_panic_value(&v))),
        Err(Signal::Fatal(msg)) => Err(msg),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IntKind {
    Int,
    Int8,
    Int16,
    Int32,
    Int64,
    Uint,
    Uint8,
    Uint16,
    Uint32,
    Uint64,
    Uintptr,
}

impl IntKind {
    fn from_type(t: &str) -> Option<IntKind> {
        Some(match t.trim() {
            "int" => IntKind::Int,
            "int8" => IntKind::Int8,
            "int16" => IntKind::Int16,
            "int32" | "rune" => IntKind::Int32,
            "int64" => IntKind::Int64,
            "uint" => IntKind::Uint,
            "uint8" | "byte" => IntKind::Uint8,
            "uint16" => IntKind::Uint16,
            "uint32" => IntKind::Uint32,
            "uint64" => IntKind::Uint64,
            "uintptr" => IntKind::Uintptr,
            _ => return None,
        })
    }

    fn bits(self) -> u64 {
        match self {
            IntKind::Int | IntKind::Int64 | IntKind::Uint | IntKind::Uint64 | IntKind::Uintptr => 64,
            IntKind::Int32 | IntKind::Uint32 => 32,
            IntKind::Int16 | IntKind::Uint16 => 16,
            IntKind::Int8 | IntKind::Uint8 => 8,
        }
    }

    fn signed(self) -> bool {
        matches!(
            self,
            IntKind::Int | IntKind::Int8 | IntKind::Int16 | IntKind::Int32 | IntKind::Int64
        )
    }
}

#[derive(Clone, Debug)]
struct ArrayVal {
    data: Rc<RefCell<Vec<Value>>>,
    elem_type: String,
}

#[derive(Clone, Debug)]
struct SliceVal {
    data: Option<Rc<RefCell<Vec<Value>>>>,
    offset: usize,
    len: usize,
    cap: usize,
    elem_type: String,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum MapKey {
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(u64),
    Str(String),
}

#[derive(Clone, Debug)]
struct MapVal {
    data: Option<Rc<RefCell<BTreeMap<MapKey, Value>>>>,
    #[allow(dead_code)]
    key_type: String,
    val_type: String,
}

#[derive(Clone, Debug)]
struct FuncVal {
    func: Rc<Function>,
    env: Option<Rc<Scope>>,
}

#[derive(Clone, Debug)]
enum Value {
    Nil,
    Bool(bool),
    Int(i64, IntKind),
    Uint(u64, IntKind),
    Float(f64),
    Str(String),
    Array(ArrayVal),
    Slice(SliceVal),
    Map(MapVal),
    Func(Rc<FuncVal>),
    Builtin(String),
    Tuple(Vec<Value>),
}

type Cell = Rc<RefCell<Value>>;

#[derive(Debug)]
struct Scope {
    vars: RefCell<HashMap<String, Cell>>,
    parent: Option<Rc<Scope>>,
}

impl Scope {
    fn new(parent: Option<Rc<Scope>>) -> Rc<Scope> {
        Rc::new(Scope {
            vars: RefCell::new(HashMap::new()),
            parent,
        })
    }

    fn lookup(&self, name: &str) -> Option<Cell> {
        if let Some(cell) = self.vars.borrow().get(name) {
            return Some(cell.clone());
        }
        match &self.parent {
            Some(parent) => parent.lookup(name),
            None => None,
        }
    }
}

#[derive(Debug)]
enum Signal {
    Panic(Value),
    Exit(i64),
    Fatal(String),
}

fn panic_str(msg: impl Into<String>) -> Signal {
    Signal::Panic(Value::Str(msg.into()))
}

fn fatal(msg: impl Into<String>) -> Signal {
    Signal::Fatal(msg.into())
}

#[derive(Clone)]
struct DeferredCall {
    callee: Value,
    args: Vec<Value>,
}

struct Frame {
    code: Rc<Function>,
    pc: usize,
    stack: Vec<Value>,
    current: Rc<Scope>,
    scope_depth: usize,
    defers: Vec<DeferredCall>,
    results: Vec<(String, String)>,
    result_values: Vec<Value>,
    named_cells: Vec<Option<Cell>>,
    recover_token: Option<Rc<RefCell<Option<Value>>>>,
    init_mode: bool,
}

struct Vm {
    program: Program,
    global: Rc<Scope>,
    output: String,
    steps: u64,
    depth: usize,
}

impl Vm {
    fn new(program: &Program) -> Vm {
        let global = Scope::new(None);
        for (name, func) in &program.functions {
            let val = Value::Func(Rc::new(FuncVal {
                func: Rc::new(func.clone()),
                env: None,
            }));
            global
                .vars
                .borrow_mut()
                .insert(name.clone(), Rc::new(RefCell::new(val)));
        }
        Vm {
            program: program.clone(),
            global,
            output: String::new(),
            steps: 0,
            depth: 0,
        }
    }

    fn run_all(&mut self) -> Result<(), Signal> {
        let init_func = Rc::new(Function {
            params: Vec::new(),
            results: Vec::new(),
            code: self.program.init.clone(),
        });
        let init_frame = Frame {
            code: init_func,
            pc: 0,
            stack: Vec::new(),
            current: self.global.clone(),
            scope_depth: 0,
            defers: Vec::new(),
            results: Vec::new(),
            result_values: Vec::new(),
            named_cells: Vec::new(),
            recover_token: None,
            init_mode: true,
        };
        self.execute_frame(init_frame)?;

        let main_func = Rc::new(self.program.functions["main"].clone());
        self.call_user(main_func, None, Vec::new(), None)?;
        Ok(())
    }

    fn call_user(
        &mut self,
        func: Rc<Function>,
        captured_env: Option<Rc<Scope>>,
        args: Vec<Value>,
        recover_token: Option<Rc<RefCell<Option<Value>>>>,
    ) -> Result<Value, Signal> {
        if self.depth >= MAX_DEPTH {
            return Err(fatal(
                "runtime: stack overflow (recursion depth limit exceeded)",
            ));
        }
        if args.len() != func.params.len() {
            return Err(fatal(format!(
                "wrong number of arguments: got {}, want {} (arity mismatch)",
                args.len(),
                func.params.len()
            )));
        }
        self.depth += 1;

        let result = (|| -> Result<Value, Signal> {
            let parent = captured_env.unwrap_or_else(|| self.global.clone());
            let base = Scope::new(Some(parent));
            {
                let mut vars = base.vars.borrow_mut();
                for (i, name) in func.params.iter().enumerate() {
                    let v = deep_copy_value(&args[i]);
                    vars.insert(name.clone(), Rc::new(RefCell::new(v)));
                }
            }
            let mut result_values = Vec::with_capacity(func.results.len());
            let mut named_cells = Vec::with_capacity(func.results.len());
            for (name, ty) in &func.results {
                let zv = zero_value(ty);
                result_values.push(zv);
                if !name.is_empty() {
                    let cell = Rc::new(RefCell::new(zero_value(ty)));
                    base.vars.borrow_mut().insert(name.clone(), cell.clone());
                    named_cells.push(Some(cell));
                } else {
                    named_cells.push(None);
                }
            }
            let frame = Frame {
                code: func.clone(),
                pc: 0,
                stack: Vec::new(),
                current: base,
                scope_depth: 0,
                defers: Vec::new(),
                results: func.results.clone(),
                result_values,
                named_cells,
                recover_token,
                init_mode: false,
            };
            self.execute_frame(frame)
        })();

        self.depth -= 1;
        result
    }

    fn execute_frame(&mut self, mut frame: Frame) -> Result<Value, Signal> {
        let body = self.run_frame_body(&mut frame);
        match body {
            Ok(()) => self.finish_frame(frame, None),
            Err(Signal::Panic(p)) => self.finish_frame(frame, Some(p)),
            Err(sig) => Err(sig),
        }
    }

    fn finish_frame(&mut self, mut frame: Frame, mut panic: Option<Value>) -> Result<Value, Signal> {
        while let Some(d) = frame.defers.pop() {
            if let Some(orig) = panic.clone() {
                let token: Rc<RefCell<Option<Value>>> = Rc::new(RefCell::new(Some(orig.clone())));
                match self.invoke_deferred(d, Some(token.clone())) {
                    Ok(_) => {
                        if token.borrow().is_some() {
                            panic = Some(orig);
                        } else {
                            panic = None;
                        }
                    }
                    Err(Signal::Panic(np)) => panic = Some(np),
                    Err(sig) => return Err(sig),
                }
            } else {
                match self.invoke_deferred(d, None) {
                    Ok(_) => {}
                    Err(Signal::Panic(np)) => panic = Some(np),
                    Err(sig) => return Err(sig),
                }
            }
        }
        if let Some(p) = panic {
            return Err(Signal::Panic(p));
        }
        let mut vals = Vec::with_capacity(frame.results.len());
        for i in 0..frame.results.len() {
            if let Some(cell) = &frame.named_cells[i] {
                vals.push(cell.borrow().clone());
            } else {
                vals.push(frame.result_values[i].clone());
            }
        }
        if vals.is_empty() {
            Ok(Value::Nil)
        } else if vals.len() == 1 {
            Ok(vals.pop().unwrap())
        } else {
            Ok(Value::Tuple(vals))
        }
    }

    fn invoke_deferred(
        &mut self,
        d: DeferredCall,
        token: Option<Rc<RefCell<Option<Value>>>>,
    ) -> Result<Value, Signal> {
        match d.callee {
            Value::Func(fv) => self.call_user(fv.func.clone(), fv.env.clone(), d.args, token),
            Value::Builtin(name) => self.invoke_builtin(&name, d.args, token),
            other => Err(fatal(format!(
                "deferred value is not callable: {}",
                format_value(&other)
            ))),
        }
    }

    fn invoke_call(
        &mut self,
        callee: Value,
        args: Vec<Value>,
        recover_token: Option<Rc<RefCell<Option<Value>>>>,
    ) -> Result<Value, Signal> {
        match callee {
            Value::Func(fv) => self.call_user(fv.func.clone(), fv.env.clone(), args, None),
            Value::Builtin(name) => self.invoke_builtin(&name, args, recover_token),
            other => Err(fatal(format!(
                "value is not callable: {}",
                format_value(&other)
            ))),
        }
    }

    fn run_frame_body(&mut self, frame: &mut Frame) -> Result<(), Signal> {
        loop {
            if frame.pc >= frame.code.code.len() {
                return Ok(());
            }
            self.steps += 1;
            if self.steps > MAX_STEPS {
                return Err(fatal("runtime error: execution limit exceeded"));
            }
            let instr = frame.code.code[frame.pc].clone();
            match instr {
                Instr::Push(lit) => {
                    frame.stack.push(literal_value(lit));
                    frame.pc += 1;
                }
                Instr::Load(name) => {
                    if let Some(cell) = frame.current.lookup(&name) {
                        let v = cell.borrow().clone();
                        frame.stack.push(v);
                    } else if let Some(v) = builtin_constant(&name) {
                        frame.stack.push(v);
                    } else if is_builtin_name(&name) {
                        frame.stack.push(Value::Builtin(name));
                    } else if name == "nil" {
                        frame.stack.push(Value::Nil);
                    } else {
                        return Err(fatal(format!("undefined variable '{name}'")));
                    }
                    frame.pc += 1;
                }
                Instr::Zero(ty) => {
                    frame.stack.push(zero_value(&ty));
                    frame.pc += 1;
                }
                Instr::Unary(op) => {
                    let v = pop(frame)?;
                    let out = unary_value(&op, &v)?;
                    frame.stack.push(out);
                    frame.pc += 1;
                }
                Instr::Binary(op) => {
                    let rhs = pop(frame)?;
                    let lhs = pop(frame)?;
                    let out = binary_value(&op, &lhs, &rhs)?;
                    frame.stack.push(out);
                    frame.pc += 1;
                }
                Instr::Jump(target) => {
                    check_jump(target, frame)?;
                    frame.pc = target;
                }
                Instr::JumpFalse(target) => {
                    check_jump(target, frame)?;
                    let v = pop(frame)?;
                    let b = match v {
                        Value::Bool(b) => b,
                        other => {
                            return Err(fatal(format!(
                                "conditional must be bool, got {}",
                                format_value(&other)
                            )))
                        }
                    };
                    if b {
                        frame.pc += 1;
                    } else {
                        frame.pc = target;
                    }
                }
                Instr::Enter => {
                    let child = Scope::new(Some(frame.current.clone()));
                    frame.current = child;
                    frame.scope_depth += 1;
                    frame.pc += 1;
                }
                Instr::Leave => {
                    if frame.scope_depth == 0 {
                        return Err(fatal("leave without matching enter"));
                    }
                    let parent = frame.current.parent.clone();
                    match parent {
                        Some(p) => {
                            frame.current = p;
                            frame.scope_depth -= 1;
                            frame.pc += 1;
                        }
                        None => return Err(fatal("leave without matching enter")),
                    }
                }
                Instr::Bind(names, declare) => {
                    let vals = pop_bind_values(frame, names.len())?;
                    for (i, name) in names.iter().enumerate() {
                        if name == "_" {
                            continue;
                        }
                        let val = &vals[i];
                        if declare {
                            if frame.init_mode {
                                let existing = self.global.vars.borrow().get(name).cloned();
                                if let Some(cell) = existing {
                                    set_cell(&cell, val)?;
                                } else {
                                    let cell = Rc::new(RefCell::new(deep_copy_value(val)));
                                    self.global
                                        .vars
                                        .borrow_mut()
                                        .insert(name.clone(), cell);
                                }
                            } else {
                                let existing = frame.current.vars.borrow().get(name).cloned();
                                if let Some(cell) = existing {
                                    set_cell(&cell, val)?;
                                } else {
                                    let cell = Rc::new(RefCell::new(deep_copy_value(val)));
                                    frame
                                        .current
                                        .vars
                                        .borrow_mut()
                                        .insert(name.clone(), cell);
                                }
                            }
                        } else if let Some(cell) = frame.current.lookup(name) {
                            set_cell(&cell, val)?;
                        } else {
                            return Err(fatal(format!("undefined variable '{name}'")));
                        }
                    }
                    frame.pc += 1;
                }
                Instr::StoreIndex => {
                    let value = pop(frame)?;
                    let index = pop(frame)?;
                    let base = pop(frame)?;
                    store_index(&base, &index, value)?;
                    frame.stack.push(Value::Nil);
                    frame.pc += 1;
                }
                Instr::Call(argc) => {
                    let (callee, args) = pop_call(frame, argc)?;
                    let out = self.invoke_call(callee, args, frame.recover_token.clone())?;
                    frame.stack.push(out);
                    frame.pc += 1;
                }
                Instr::Defer(argc) => {
                    let (callee, args) = pop_call(frame, argc)?;
                    let args = args.iter().map(deep_copy_value).collect();
                    frame.defers.push(DeferredCall { callee, args });
                    frame.pc += 1;
                }
                Instr::Return(n) => {
                    do_return(frame, n)?;
                    return Ok(());
                }
                Instr::Drop => {
                    pop(frame)?;
                    frame.pc += 1;
                }
                Instr::List(ty, count) => {
                    let mut items = pop_n_values(frame, count)?;
                    items.reverse(); // popped last-to-first; restore source order
                    let v = build_list(&ty, items)?;
                    frame.stack.push(v);
                    frame.pc += 1;
                }
                Instr::Slice => {
                    let hi = pop(frame)?;
                    let lo = pop(frame)?;
                    let base = pop(frame)?;
                    let v = slice_value(&base, &lo, &hi)?;
                    frame.stack.push(v);
                    frame.pc += 1;
                }
                Instr::Index => {
                    let index = pop(frame)?;
                    let base = pop(frame)?;
                    let v = index_value(&base, &index)?;
                    frame.stack.push(v);
                    frame.pc += 1;
                }
                Instr::Closure(f) => {
                    let fv = FuncVal {
                        func: Rc::new(f),
                        env: Some(frame.current.clone()),
                    };
                    frame.stack.push(Value::Func(Rc::new(fv)));
                    frame.pc += 1;
                }
            }
        }
    }

    fn invoke_builtin(
        &mut self,
        name: &str,
        args: Vec<Value>,
        recover_token: Option<Rc<RefCell<Option<Value>>>>,
    ) -> Result<Value, Signal> {
        match name {
            "recover" => {
                check_arity(name, &args, 0, 0)?;
                if let Some(tok) = recover_token {
                    Ok(tok.borrow_mut().take().unwrap_or(Value::Nil))
                } else {
                    Ok(Value::Nil)
                }
            }
            "panic" => {
                check_arity(name, &args, 1, 1)?;
                Err(Signal::Panic(args.into_iter().next().unwrap()))
            }
            "os.Exit" => {
                check_arity(name, &args, 1, 1)?;
                let code = value_as_i64(&args[0])?;
                Err(Signal::Exit(code))
            }
            "print" => {
                let s = format_print_args(&args, false);
                self.output.push_str(&s);
                Ok(Value::Nil)
            }
            "println" => {
                let s = format_print_args(&args, true);
                self.output.push_str(&s);
                Ok(Value::Nil)
            }
            "fmt.Println" => {
                let s = format_print_args(&args, true);
                let n = s.len() as i64;
                self.output.push_str(&s);
                Ok(Value::Tuple(vec![
                    Value::Int(n, IntKind::Int),
                    Value::Nil,
                ]))
            }
            "fmt.Print" => {
                let s = format_print_args(&args, false);
                let n = s.len() as i64;
                self.output.push_str(&s);
                Ok(Value::Tuple(vec![
                    Value::Int(n, IntKind::Int),
                    Value::Nil,
                ]))
            }
            "fmt.Printf" => {
                check_arity(name, &args, 1, usize::MAX)?;
                let fmt = value_as_str(&args[0])?;
                let s = format_printf(&fmt, &args[1..]);
                let n = s.len() as i64;
                self.output.push_str(&s);
                Ok(Value::Tuple(vec![
                    Value::Int(n, IntKind::Int),
                    Value::Nil,
                ]))
            }
            "fmt.Sprintf" => {
                check_arity(name, &args, 1, usize::MAX)?;
                let fmt = value_as_str(&args[0])?;
                Ok(Value::Str(format_printf(&fmt, &args[1..])))
            }
            "fmt.Sprint" => Ok(Value::Str(format_print_args(&args, false))),
            "fmt.Sprintln" => Ok(Value::Str(format_print_args(&args, true))),
            "len" => {
                check_arity(name, &args, 1, 1)?;
                let n = match &args[0] {
                    Value::Str(s) => s.len() as i64,
                    Value::Slice(s) => s.len as i64,
                    Value::Array(a) => a.data.borrow().len() as i64,
                    Value::Map(m) => match &m.data {
                        Some(d) => d.borrow().len() as i64,
                        None => 0,
                    },
                    Value::Nil => 0,
                    other => {
                        return Err(fatal(format!(
                            "invalid argument to len: {}",
                            format_value(other)
                        )))
                    }
                };
                Ok(Value::Int(n, IntKind::Int))
            }
            "cap" => {
                check_arity(name, &args, 1, 1)?;
                let n = match &args[0] {
                    Value::Slice(s) => s.cap as i64,
                    Value::Array(a) => a.data.borrow().len() as i64,
                    Value::Nil => 0,
                    other => {
                        return Err(fatal(format!(
                            "invalid argument to cap: {}",
                            format_value(other)
                        )))
                    }
                };
                Ok(Value::Int(n, IntKind::Int))
            }
            "make" => builtin_make(&args),
            "append" => builtin_append(&args),
            "copy" => builtin_copy(&args),
            "delete" => builtin_delete(&args),
            "clear" => builtin_clear(&args),
            "min" | "max" => builtin_minmax(name == "max", &args),
            "$range" => builtin_range(&args),
            "string" => builtin_string(&args),
            "[]byte" => builtin_bytes_conversion(&args),
            "[]rune" => builtin_runes_conversion(&args),
            "int" | "int8" | "int16" | "int32" | "int64" | "uint" | "uint8" | "uint16"
            | "uint32" | "uint64" | "uintptr" | "byte" | "rune" | "float32" | "float64"
            | "bool" => {
                check_arity(name, &args, 1, 1)?;
                convert_builtin(name, &args[0])
            }
            "strings.ToUpper" => str1(args, |s| s.to_uppercase()),
            "strings.ToLower" => str1(args, |s| s.to_lowercase()),
            "strings.TrimSpace" => str1(args, |s| s.trim().to_string()),
            "strings.Contains" => {
                check_arity(name, &args, 2, 2)?;
                let a = value_as_str(&args[0])?;
                let b = value_as_str(&args[1])?;
                Ok(Value::Bool(a.contains(&b)))
            }
            "strings.HasPrefix" => {
                check_arity(name, &args, 2, 2)?;
                let a = value_as_str(&args[0])?;
                let b = value_as_str(&args[1])?;
                Ok(Value::Bool(a.starts_with(&b)))
            }
            "strings.HasSuffix" => {
                check_arity(name, &args, 2, 2)?;
                let a = value_as_str(&args[0])?;
                let b = value_as_str(&args[1])?;
                Ok(Value::Bool(a.ends_with(&b)))
            }
            "strings.Index" => {
                check_arity(name, &args, 2, 2)?;
                let a = value_as_str(&args[0])?;
                let b = value_as_str(&args[1])?;
                let idx = a.find(&b).map(|i| i as i64).unwrap_or(-1);
                Ok(Value::Int(idx, IntKind::Int))
            }
            "strings.LastIndex" => {
                check_arity(name, &args, 2, 2)?;
                let a = value_as_str(&args[0])?;
                let b = value_as_str(&args[1])?;
                let idx = a.rfind(&b).map(|i| i as i64).unwrap_or(-1);
                Ok(Value::Int(idx, IntKind::Int))
            }
            "strings.Split" => {
                check_arity(name, &args, 2, 2)?;
                let a = value_as_str(&args[0])?;
                let sep = value_as_str(&args[1])?;
                let parts: Vec<Value> = if sep.is_empty() {
                    a.chars().map(|c| Value::Str(c.to_string())).collect()
                } else {
                    a.split(&sep).map(|s| Value::Str(s.to_string())).collect()
                };
                let n = parts.len();
                Ok(Value::Slice(SliceVal {
                    data: Some(Rc::new(RefCell::new(parts))),
                    offset: 0,
                    len: n,
                    cap: n,
                    elem_type: "string".to_string(),
                }))
            }
            "strings.Join" => {
                check_arity(name, &args, 2, 2)?;
                let sep = value_as_str(&args[1])?;
                let parts = match &args[0] {
                    Value::Slice(s) => {
                        if let Some(data) = &s.data {
                            let b = data.borrow();
                            let mut out = Vec::new();
                            let mut ok = true;
                            for i in 0..s.len {
                                match &b[s.offset + i] {
                                    Value::Str(x) => out.push(x.clone()),
                                    _ => {
                                        ok = false;
                                        break;
                                    }
                                }
                            }
                            if ok {
                                out.join(&sep)
                            } else {
                                return Err(fatal("strings.Join: slice element is not string"));
                            }
                        } else {
                            String::new()
                        }
                    }
                    _ => return Err(fatal("strings.Join: first argument is not a slice")),
                };
                Ok(Value::Str(parts))
            }
            "strings.ReplaceAll" => {
                check_arity(name, &args, 3, 3)?;
                let a = value_as_str(&args[0])?;
                let old = value_as_str(&args[1])?;
                let new = value_as_str(&args[2])?;
                Ok(Value::Str(a.replace(&old, &new)))
            }
            "strings.Repeat" => {
                check_arity(name, &args, 2, 2)?;
                let a = value_as_str(&args[0])?;
                let n = value_as_i64(&args[1])?;
                if n < 0 {
                    return Err(panic_str("strings: negative Repeat count"));
                }
                Ok(Value::Str(a.repeat(n as usize)))
            }
            "strings.Count" => {
                check_arity(name, &args, 2, 2)?;
                let a = value_as_str(&args[0])?;
                let b = value_as_str(&args[1])?;
                let count = if b.is_empty() {
                    a.chars().count() as i64 + 1
                } else {
                    a.matches(&b).count() as i64
                };
                Ok(Value::Int(count, IntKind::Int))
            }
            "strings.Trim" => {
                check_arity(name, &args, 2, 2)?;
                let a = value_as_str(&args[0])?;
                let cut = value_as_str(&args[1])?;
                let set: Vec<char> = cut.chars().collect();
                Ok(Value::Str(
                    a.trim_matches(|c| set.contains(&c)).to_string(),
                ))
            }
            "strings.TrimPrefix" => {
                check_arity(name, &args, 2, 2)?;
                let a = value_as_str(&args[0])?;
                let p = value_as_str(&args[1])?;
                Ok(Value::Str(a.strip_prefix(&p).unwrap_or(&a).to_string()))
            }
            "strings.TrimSuffix" => {
                check_arity(name, &args, 2, 2)?;
                let a = value_as_str(&args[0])?;
                let p = value_as_str(&args[1])?;
                Ok(Value::Str(a.strip_suffix(&p).unwrap_or(&a).to_string()))
            }
            "strconv.Itoa" => {
                check_arity(name, &args, 1, 1)?;
                let s = match &args[0] {
                    Value::Int(n, _) => n.to_string(),
                    Value::Uint(u, _) => u.to_string(),
                    other => {
                        return Err(fatal(format!(
                            "strconv.Itoa: invalid argument {}",
                            format_value(other)
                        )))
                    }
                };
                Ok(Value::Str(s))
            }
            "strconv.Atoi" => {
                check_arity(name, &args, 1, 1)?;
                let s = value_as_str(&args[0])?;
                match s.parse::<i64>() {
                    Ok(n) => Ok(Value::Tuple(vec![
                        Value::Int(n, IntKind::Int),
                        Value::Nil,
                    ])),
                    Err(_) => Ok(Value::Tuple(vec![
                        Value::Int(0, IntKind::Int),
                        Value::Str(format!("strconv.Atoi: parsing {s:?}: invalid syntax")),
                    ])),
                }
            }
            "strconv.FormatBool" => {
                check_arity(name, &args, 1, 1)?;
                match args[0] {
                    Value::Bool(b) => Ok(Value::Str(if b { "true" } else { "false" }.into())),
                    _ => Err(fatal("strconv.FormatBool: argument is not bool")),
                }
            }
            "strconv.ParseBool" => {
                check_arity(name, &args, 1, 1)?;
                let s = value_as_str(&args[0])?;
                let val = match s.as_str() {
                    "1" | "t" | "T" | "true" | "TRUE" | "True" => Some(true),
                    "0" | "f" | "F" | "false" | "FALSE" | "False" => Some(false),
                    _ => None,
                };
                match val {
                    Some(b) => Ok(Value::Tuple(vec![Value::Bool(b), Value::Nil])),
                    None => Ok(Value::Tuple(vec![
                        Value::Bool(false),
                        Value::Str(format!("strconv.ParseBool: parsing {s:?}: invalid syntax")),
                    ])),
                }
            }
            "strconv.Quote" => {
                check_arity(name, &args, 1, 1)?;
                let s = value_as_str(&args[0])?;
                Ok(Value::Str(go_quote_str(&s)))
            }
            "strconv.FormatInt" => {
                check_arity(name, &args, 2, 2)?;
                let n = value_as_i64(&args[0])?;
                let base = value_as_i64(&args[1])?;
                Ok(Value::Str(format_int_base(n as i128, base as u32)))
            }
            _ if name.starts_with("math.") => self.math_builtin(name, &args),
            _ => Err(fatal(format!("unknown builtin '{name}'"))),
        }
    }

    fn math_builtin(&mut self, name: &str, args: &[Value]) -> Result<Value, Signal> {
        let f1 = |args: &[Value]| -> Result<f64, Signal> {
            check_arity(name, args, 1, 1)?;
            value_as_f64(&args[0])
        };
        let f2 = |args: &[Value]| -> Result<(f64, f64), Signal> {
            check_arity(name, args, 2, 2)?;
            Ok((value_as_f64(&args[0])?, value_as_f64(&args[1])?))
        };
        match name {
            "math.Sqrt" => Ok(Value::Float(f1(args)?.sqrt())),
            "math.Abs" => Ok(Value::Float(f1(args)?.abs())),
            "math.Floor" => Ok(Value::Float(f1(args)?.floor())),
            "math.Ceil" => Ok(Value::Float(f1(args)?.ceil())),
            "math.Trunc" => Ok(Value::Float(f1(args)?.trunc())),
            "math.Round" => Ok(Value::Float(f1(args)?.round())),
            "math.Sin" => Ok(Value::Float(f1(args)?.sin())),
            "math.Cos" => Ok(Value::Float(f1(args)?.cos())),
            "math.Tan" => Ok(Value::Float(f1(args)?.tan())),
            "math.Asin" => Ok(Value::Float(f1(args)?.asin())),
            "math.Acos" => Ok(Value::Float(f1(args)?.acos())),
            "math.Atan" => Ok(Value::Float(f1(args)?.atan())),
            "math.Sinh" => Ok(Value::Float(f1(args)?.sinh())),
            "math.Cosh" => Ok(Value::Float(f1(args)?.cosh())),
            "math.Tanh" => Ok(Value::Float(f1(args)?.tanh())),
            "math.Exp" => Ok(Value::Float(f1(args)?.exp())),
            "math.Exp2" => Ok(Value::Float(f1(args)?.exp2())),
            "math.Log" => Ok(Value::Float(f1(args)?.ln())),
            "math.Log2" => Ok(Value::Float(f1(args)?.log2())),
            "math.Log10" => Ok(Value::Float(f1(args)?.log10())),
            "math.Cbrt" => Ok(Value::Float(f1(args)?.cbrt())),
            "math.IsNaN" => Ok(Value::Bool(f1(args)?.is_nan())),
            "math.IsInf" => Ok(Value::Bool(f1(args)?.is_infinite())),
            "math.Signbit" => Ok(Value::Bool(f1(args)?.is_sign_negative())),
            "math.Pow" => {
                let (a, b) = f2(args)?;
                Ok(Value::Float(a.powf(b)))
            }
            "math.Atan2" => {
                let (a, b) = f2(args)?;
                Ok(Value::Float(a.atan2(b)))
            }
            "math.Hypot" => {
                let (a, b) = f2(args)?;
                Ok(Value::Float(a.hypot(b)))
            }
            "math.Mod" => {
                let (a, b) = f2(args)?;
                Ok(Value::Float(a % b))
            }
            "math.Copysign" => {
                let (a, b) = f2(args)?;
                Ok(Value::Float(a.copysign(b)))
            }
            "math.Max" => {
                let (a, b) = f2(args)?;
                Ok(Value::Float(if a.is_nan() || b.is_nan() {
                    f64::NAN
                } else if a > b {
                    a
                } else {
                    b
                }))
            }
            "math.Min" => {
                let (a, b) = f2(args)?;
                Ok(Value::Float(if a.is_nan() || b.is_nan() {
                    f64::NAN
                } else if a < b {
                    a
                } else {
                    b
                }))
            }
            "math.NaN" => {
                check_arity(name, args, 0, 0)?;
                Ok(Value::Float(f64::NAN))
            }
            "math.Inf" => {
                check_arity(name, args, 1, 1)?;
                let sign = value_as_i64(&args[0])?;
                Ok(Value::Float(if sign >= 0 {
                    f64::INFINITY
                } else {
                    f64::NEG_INFINITY
                }))
            }
            _ => Err(fatal(format!("unknown math builtin '{name}'"))),
        }
    }
}

// ---------------------------------------------------------------------------
// Stack helpers and binding
// ---------------------------------------------------------------------------

fn pop(frame: &mut Frame) -> Result<Value, Signal> {
    frame.stack.pop().ok_or_else(|| fatal("stack underflow"))
}

fn pop_n_values(frame: &mut Frame, n: usize) -> Result<Vec<Value>, Signal> {
    if frame.stack.len() < n {
        return Err(fatal("stack underflow"));
    }
    let mut vals = Vec::with_capacity(n);
    for _ in 0..n {
        vals.push(frame.stack.pop().unwrap());
    }
    Ok(vals)
}

fn pop_bind_values(frame: &mut Frame, names_len: usize) -> Result<Vec<Value>, Signal> {
    if names_len == 0 {
        return Ok(Vec::new());
    }
    if names_len > 1 {
        if matches!(frame.stack.last(), Some(Value::Tuple(_))) {
            let top = frame.stack.pop().unwrap();
            if let Value::Tuple(elems) = top {
                if elems.len() != names_len {
                    return Err(fatal(format!(
                        "assignment mismatch: tuple has {} values, need {}",
                        elems.len(),
                        names_len
                    )));
                }
                return Ok(elems);
            }
        }
    }
    if frame.stack.len() < names_len {
        return Err(fatal("stack underflow"));
    }
    let mut vals = Vec::with_capacity(names_len);
    for _ in 0..names_len {
        vals.push(frame.stack.pop().unwrap());
    }
    vals.reverse();
    Ok(vals)
}

fn expand_tuples(vals: Vec<Value>) -> Vec<Value> {
    let mut out = Vec::with_capacity(vals.len());
    for v in vals {
        match v {
            Value::Tuple(elems) => out.extend(elems),
            other => out.push(other),
        }
    }
    out
}

fn pop_call(frame: &mut Frame, argc: usize) -> Result<(Value, Vec<Value>), Signal> {
    if frame.stack.len() < argc + 1 {
        return Err(fatal("stack underflow"));
    }
    let mut raw = Vec::with_capacity(argc);
    for _ in 0..argc {
        raw.push(frame.stack.pop().unwrap());
    }
    raw.reverse();
    let callee = frame.stack.pop().unwrap();
    let args = expand_tuples(raw);
    Ok((callee, args))
}

fn do_return(frame: &mut Frame, n: usize) -> Result<(), Signal> {
    if n == 0 {
        return Ok(());
    }
    let mut vals = pop_n_values(frame, n)?;
    vals.reverse();
    if vals.len() == 1 && frame.results.len() > 1 {
        if let Value::Tuple(elems) = &vals[0] {
            if elems.len() == frame.results.len() {
                let elems = elems.clone();
                vals = elems;
            }
        }
    }
    if frame.results.is_empty() {
        return Ok(());
    }
    if vals.len() != frame.results.len() {
        return Err(fatal(format!(
            "return value count mismatch: got {}, want {}",
            vals.len(),
            frame.results.len()
        )));
    }
    for i in 0..vals.len() {
        let v = deep_copy_value(&vals[i]);
        if let Some(cell) = &frame.named_cells[i] {
            set_cell(cell, &v)?;
        }
        frame.result_values[i] = v;
    }
    Ok(())
}

fn set_cell(cell: &Cell, val: &Value) -> Result<(), Signal> {
    let newv = deep_copy_value(val);
    let mut old = cell.borrow_mut();
    if let (Value::Array(old_a), Value::Array(new_a)) = (&*old, &newv) {
        if old_a.data.borrow().len() == new_a.data.borrow().len() {
            let elems = new_a.data.borrow().clone();
            *old_a.data.borrow_mut() = elems;
            return Ok(());
        }
    }
    *old = newv;
    Ok(())
}

fn check_jump(target: usize, frame: &Frame) -> Result<(), Signal> {
    if target > frame.code.code.len() {
        return Err(fatal(format!(
            "invalid jump target {target} at pc {} (pc out of range, code len {})",
            frame.pc,
            frame.code.code.len()
        )));
    }
    Ok(())
}

fn literal_value(lit: Literal) -> Value {
    match lit {
        Literal::Int(n) => Value::Int(n, IntKind::Int),
        Literal::Float(f) => Value::Float(f),
        Literal::Bool(b) => Value::Bool(b),
        Literal::Str(s) => Value::Str(s),
        Literal::Nil => Value::Nil,
    }
}

fn deep_copy_value(v: &Value) -> Value {
    match v {
        Value::Array(a) => {
            let elems: Vec<Value> = a.data.borrow().iter().map(deep_copy_value).collect();
            Value::Array(ArrayVal {
                data: Rc::new(RefCell::new(elems)),
                elem_type: a.elem_type.clone(),
            })
        }
        Value::Tuple(vs) => Value::Tuple(vs.iter().map(deep_copy_value).collect()),
        other => other.clone(),
    }
}

// ---------------------------------------------------------------------------
// Type parsing and zero values
// ---------------------------------------------------------------------------

fn parse_slice_type(ty: &str) -> Option<String> {
    let t = ty.trim();
    t.strip_prefix("[]").map(|s| s.trim().to_string())
}

fn parse_array_type(ty: &str) -> Option<(Option<usize>, String)> {
    let t = ty.trim();
    if !t.starts_with('[') {
        return None;
    }
    let end = t.find(']')?;
    let inside = &t[1..end];
    let elem = t[end + 1..].trim().to_string();
    if inside.trim() == "..." {
        Some((None, elem))
    } else {
        let n: usize = inside.trim().parse().ok()?;
        Some((Some(n), elem))
    }
}

fn parse_map_type(ty: &str) -> Option<(String, String)> {
    let t = ty.trim();
    let rest = t.strip_prefix("map[")?;
    let mut depth = 1usize;
    for (i, ch) in rest.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    let key = rest[..i].trim().to_string();
                    let val = rest[i + 1..].trim().to_string();
                    return Some((key, val));
                }
            }
            _ => {}
        }
    }
    None
}

fn zero_value(ty: &str) -> Value {
    let t = ty.trim();
    if let Some(kind) = IntKind::from_type(t) {
        return if kind.signed() {
            Value::Int(0, kind)
        } else {
            Value::Uint(0, kind)
        };
    }
    match t {
        "float64" | "float32" => Value::Float(0.0),
        "bool" => Value::Bool(false),
        "string" => Value::Str(String::new()),
        _ => {
            if let Some(elem) = parse_slice_type(t) {
                Value::Slice(SliceVal {
                    data: None,
                    offset: 0,
                    len: 0,
                    cap: 0,
                    elem_type: elem,
                })
            } else if let Some((n, elem)) = parse_array_type(t) {
                let n = n.unwrap_or(0).min(MAX_ALLOC);
                let mut data = Vec::with_capacity(n);
                for _ in 0..n {
                    data.push(zero_value(&elem));
                }
                Value::Array(ArrayVal {
                    data: Rc::new(RefCell::new(data)),
                    elem_type: elem,
                })
            } else if let Some((k, v)) = parse_map_type(t) {
                Value::Map(MapVal {
                    data: None,
                    key_type: k,
                    val_type: v,
                })
            } else {
                Value::Nil
            }
        }
    }
}

fn builtin_constant(name: &str) -> Option<Value> {
    let f = |x: f64| Some(Value::Float(x));
    match name {
        "math.Pi" => f(std::f64::consts::PI),
        "math.E" => f(std::f64::consts::E),
        "math.Sqrt2" => f(std::f64::consts::SQRT_2),
        "math.Ln2" => f(std::f64::consts::LN_2),
        "math.Log2E" => f(std::f64::consts::LOG2_E),
        "math.Ln10" => f(std::f64::consts::LN_10),
        "math.Log10E" => f(std::f64::consts::LOG10_E),
        "math.Phi" => f(1.6180339887498948),
        "math.MaxFloat64" => f(f64::MAX),
        "math.SmallestNonzeroFloat64" => f(5e-324),
        "math.MaxFloat32" => f(f32::MAX as f64),
        "math.SmallestNonzeroFloat32" => f(1.4e-45),
        "math.MaxInt" | "math.MaxInt64" => Some(Value::Int(i64::MAX, IntKind::Int)),
        "math.MinInt" | "math.MinInt64" => Some(Value::Int(i64::MIN, IntKind::Int)),
        "math.MaxInt32" => Some(Value::Int(i32::MAX as i64, IntKind::Int)),
        "math.MinInt32" => Some(Value::Int(i32::MIN as i64, IntKind::Int)),
        "math.MaxInt16" => Some(Value::Int(i16::MAX as i64, IntKind::Int)),
        "math.MinInt16" => Some(Value::Int(i16::MIN as i64, IntKind::Int)),
        "math.MaxInt8" => Some(Value::Int(i8::MAX as i64, IntKind::Int)),
        "math.MinInt8" => Some(Value::Int(i8::MIN as i64, IntKind::Int)),
        "math.MaxUint8" => Some(Value::Uint(u8::MAX as u64, IntKind::Uint8)),
        "math.MaxUint16" => Some(Value::Uint(u16::MAX as u64, IntKind::Uint16)),
        "math.MaxUint32" => Some(Value::Uint(u32::MAX as u64, IntKind::Uint32)),
        "math.MaxUint64" => Some(Value::Uint(u64::MAX, IntKind::Uint64)),
        "math.MaxUint" => Some(Value::Uint(u64::MAX, IntKind::Uint)),
        _ => None,
    }
}

fn is_builtin_name(name: &str) -> bool {
    if name.starts_with('$') {
        return name == "$range";
    }
    if name.starts_with("fmt.")
        || name.starts_with("math.")
        || name.starts_with("strings.")
        || name.starts_with("strconv.")
        || name.starts_with("os.")
    {
        return true;
    }
    matches!(
        name,
        "len"
            | "cap"
            | "append"
            | "copy"
            | "delete"
            | "make"
            | "new"
            | "clear"
            | "min"
            | "max"
            | "panic"
            | "recover"
            | "print"
            | "println"
            | "int"
            | "int8"
            | "int16"
            | "int32"
            | "int64"
            | "uint"
            | "uint8"
            | "uint16"
            | "uint32"
            | "uint64"
            | "uintptr"
            | "byte"
            | "rune"
            | "float32"
            | "float64"
            | "string"
            | "bool"
            | "[]byte"
            | "[]rune"
    )
}

// ---------------------------------------------------------------------------
// Containers: list/slice/index/store
// ---------------------------------------------------------------------------

fn build_list(ty: &str, items: Vec<Value>) -> Result<Value, Signal> {
    let t = ty.trim();
    if let Some(elem) = parse_slice_type(t) {
        let copied: Vec<Value> = items.iter().map(deep_copy_value).collect();
        let n = copied.len();
        return Ok(Value::Slice(SliceVal {
            data: Some(Rc::new(RefCell::new(copied))),
            offset: 0,
            len: n,
            cap: n,
            elem_type: elem,
        }));
    }
    if let Some((len_opt, elem)) = parse_array_type(t) {
        let n = len_opt.unwrap_or(items.len());
        if items.len() > n {
            return Err(panic_str("array literal has too many elements"));
        }
        if n > MAX_ALLOC {
            return Err(panic_str("array length out of range"));
        }
        let mut data: Vec<Value> = items.iter().map(deep_copy_value).collect();
        while data.len() < n {
            data.push(zero_value(&elem));
        }
        return Ok(Value::Array(ArrayVal {
            data: Rc::new(RefCell::new(data)),
            elem_type: elem,
        }));
    }
    if let Some((k, v)) = parse_map_type(t) {
        let map: Rc<RefCell<BTreeMap<MapKey, Value>>> =
            Rc::new(RefCell::new(BTreeMap::new()));
        let mut i = 0;
        while i + 1 < items.len() {
            let key = value_as_key(&items[i])?;
            let val = deep_copy_value(&items[i + 1]);
            map.borrow_mut().insert(key, val);
            i += 2;
        }
        return Ok(Value::Map(MapVal {
            data: Some(map),
            key_type: k,
            val_type: v,
        }));
    }
    Err(fatal(format!("unsupported composite literal type '{ty}'")))
}

fn value_as_i64(v: &Value) -> Result<i64, Signal> {
    match v {
        Value::Int(n, _) => Ok(*n),
        Value::Uint(u, _) => Ok(*u as i64),
        other => Err(fatal(format!(
            "expected integer, got {}",
            format_value(other)
        ))),
    }
}

fn value_as_f64(v: &Value) -> Result<f64, Signal> {
    match v {
        Value::Float(f) => Ok(*f),
        Value::Int(n, _) => Ok(*n as f64),
        Value::Uint(u, _) => Ok(*u as f64),
        other => Err(fatal(format!(
            "expected number, got {}",
            format_value(other)
        ))),
    }
}

fn value_as_str(v: &Value) -> Result<String, Signal> {
    match v {
        Value::Str(s) => Ok(s.clone()),
        other => Err(fatal(format!(
            "expected string, got {}",
            format_value(other)
        ))),
    }
}

fn value_as_key(v: &Value) -> Result<MapKey, Signal> {
    match v {
        Value::Str(s) => Ok(MapKey::Str(s.clone())),
        Value::Int(n, _) => Ok(MapKey::Int(*n)),
        Value::Uint(u, _) => Ok(MapKey::Uint(*u)),
        Value::Bool(b) => Ok(MapKey::Bool(*b)),
        Value::Float(f) => Ok(MapKey::Float(f.to_bits())),
        other => Err(fatal(format!(
            "invalid map key of type {}",
            format_value(other)
        ))),
    }
}

fn index_value(base: &Value, index: &Value) -> Result<Value, Signal> {
    match base {
        Value::Slice(s) => {
            let i = value_as_i64(index)?;
            if i < 0 || i as u64 >= s.len as u64 {
                return Err(panic_str(format!(
                    "runtime error: index out of range [{}] with length {}",
                    i, s.len
                )));
            }
            match &s.data {
                Some(data) => Ok(data.borrow()[s.offset + i as usize].clone()),
                None => Err(panic_str("runtime error: index out of range")),
            }
        }
        Value::Array(a) => {
            let i = value_as_i64(index)?;
            let data = a.data.borrow();
            if i < 0 || i as u64 >= data.len() as u64 {
                return Err(panic_str(format!(
                    "runtime error: index out of range [{}] with length {}",
                    i,
                    data.len()
                )));
            }
            Ok(data[i as usize].clone())
        }
        Value::Str(s) => {
            let i = value_as_i64(index)?;
            let bytes = s.as_bytes();
            if i < 0 || i as u64 >= bytes.len() as u64 {
                return Err(panic_str(format!(
                    "runtime error: index out of range [{}] with length {}",
                    i,
                    bytes.len()
                )));
            }
            Ok(Value::Uint(bytes[i as usize] as u64, IntKind::Uint8))
        }
        Value::Map(m) => {
            let key = value_as_key(index)?;
            let val = match &m.data {
                Some(data) => data.borrow().get(&key).cloned(),
                None => None,
            };
            Ok(val.unwrap_or_else(|| zero_value(&m.val_type)))
        }
        Value::Nil => Err(panic_str("runtime error: invalid memory address or nil pointer dereference")),
        other => Err(fatal(format!(
            "cannot index value of type {}",
            format_value(other)
        ))),
    }
}

fn store_index(base: &Value, index: &Value, value: Value) -> Result<(), Signal> {
    match base {
        Value::Slice(s) => {
            let i = value_as_i64(index)?;
            if i < 0 || i as u64 >= s.len as u64 {
                return Err(panic_str(format!(
                    "runtime error: index out of range [{}] with length {}",
                    i, s.len
                )));
            }
            match &s.data {
                Some(data) => {
                    data.borrow_mut()[s.offset + i as usize] = deep_copy_value(&value);
                    Ok(())
                }
                None => Err(panic_str("runtime error: index out of range")),
            }
        }
        Value::Array(a) => {
            let i = value_as_i64(index)?;
            let mut data = a.data.borrow_mut();
            if i < 0 || i as u64 >= data.len() as u64 {
                return Err(panic_str(format!(
                    "runtime error: index out of range [{}] with length {}",
                    i,
                    data.len()
                )));
            }
            data[i as usize] = deep_copy_value(&value);
            Ok(())
        }
        Value::Map(m) => {
            let key = value_as_key(index)?;
            match &m.data {
                Some(data) => {
                    data.borrow_mut().insert(key, deep_copy_value(&value));
                    Ok(())
                }
                None => Err(panic_str("assignment to entry in nil map")),
            }
        }
        Value::Str(_) => Err(panic_str("cannot assign to string index")),
        other => Err(fatal(format!(
            "cannot assign to index of value {}",
            format_value(other)
        ))),
    }
}

fn slice_bound(v: &Value, default: i64) -> Result<i64, Signal> {
    match v {
        Value::Nil => Ok(default),
        other => value_as_i64(other),
    }
}

fn slice_value(base: &Value, lo_v: &Value, hi_v: &Value) -> Result<Value, Signal> {
    match base {
        Value::Str(s) => {
            let bytes = s.as_bytes();
            let len = bytes.len() as i64;
            let lo = slice_bound(lo_v, 0)?;
            let hi = slice_bound(hi_v, len)?;
            if lo < 0 || hi < lo || hi > len {
                return Err(panic_str(format!(
                    "runtime error: slice bounds out of range [{}:{}] with length {}",
                    lo, hi, len
                )));
            }
            let slice = &bytes[lo as usize..hi as usize];
            Ok(Value::Str(String::from_utf8_lossy(slice).into_owned()))
        }
        Value::Array(a) => {
            let data = a.data.borrow();
            let n = data.len() as i64;
            let lo = slice_bound(lo_v, 0)?;
            let hi = slice_bound(hi_v, n)?;
            if lo < 0 || hi < lo || hi > n {
                return Err(panic_str(format!(
                    "runtime error: slice bounds out of range [{}:{}] with capacity {}",
                    lo, hi, n
                )));
            }
            drop(data);
            let new_len = (hi - lo) as usize;
            let new_cap = (n - lo) as usize;
            Ok(Value::Slice(SliceVal {
                data: Some(a.data.clone()),
                offset: lo as usize,
                len: new_len,
                cap: new_cap,
                elem_type: a.elem_type.clone(),
            }))
        }
        Value::Slice(s) => {
            let len = s.len as i64;
            let cap = s.cap as i64;
            let lo = slice_bound(lo_v, 0)?;
            let hi = slice_bound(hi_v, len)?;
            if lo < 0 || hi < lo || hi > cap {
                return Err(panic_str(format!(
                    "runtime error: slice bounds out of range [{}:{}] with capacity {}",
                    lo, hi, cap
                )));
            }
            if s.data.is_none() {
                if lo != 0 || hi != 0 {
                    return Err(panic_str("runtime error: slice bounds out of range"));
                }
                return Ok(Value::Slice(SliceVal {
                    data: None,
                    offset: 0,
                    len: 0,
                    cap: 0,
                    elem_type: s.elem_type.clone(),
                }));
            }
            Ok(Value::Slice(SliceVal {
                data: s.data.clone(),
                offset: s.offset + lo as usize,
                len: (hi - lo) as usize,
                cap: (cap - lo) as usize,
                elem_type: s.elem_type.clone(),
            }))
        }
        Value::Nil => Err(panic_str("runtime error: slice of nil")),
        other => Err(fatal(format!(
            "cannot slice value of type {}",
            format_value(other)
        ))),
    }
}

fn builtin_make(args: &[Value]) -> Result<Value, Signal> {
    if args.is_empty() || args.len() > 3 {
        return Err(fatal("make: wrong number of arguments"));
    }
    let ty = value_as_str(&args[0])?;
    if let Some(elem) = parse_slice_type(&ty) {
        let len = if args.len() >= 2 {
            value_as_i64(&args[1])?
        } else {
            0
        };
        let cap = if args.len() >= 3 {
            value_as_i64(&args[2])?
        } else {
            len
        };
        if len < 0 || cap < len || cap as usize > MAX_ALLOC {
            return Err(panic_str(format!(
                "runtime error: makeslice: len out of range (len={}, cap={})",
                len, cap
            )));
        }
        let cap_u = cap as usize;
        let mut data = Vec::with_capacity(cap_u);
        for _ in 0..cap_u {
            data.push(zero_value(&elem));
        }
        return Ok(Value::Slice(SliceVal {
            data: Some(Rc::new(RefCell::new(data))),
            offset: 0,
            len: len as usize,
            cap: cap_u,
            elem_type: elem,
        }));
    }
    if let Some((k, v)) = parse_map_type(&ty) {
        return Ok(Value::Map(MapVal {
            data: Some(Rc::new(RefCell::new(BTreeMap::new()))),
            key_type: k,
            val_type: v,
        }));
    }
    Err(panic_str(format!("runtime error: cannot make type {ty}")))
}

fn builtin_append(args: &[Value]) -> Result<Value, Signal> {
    if args.is_empty() {
        return Err(fatal("append: missing slice argument"));
    }
    let slice = match &args[0] {
        Value::Slice(s) => s.clone(),
        Value::Nil => SliceVal {
            data: None,
            offset: 0,
            len: 0,
            cap: 0,
            elem_type: String::new(),
        },
        other => {
            return Err(fatal(format!(
                "append: first argument must be a slice, got {}",
                format_value(other)
            )))
        }
    };
    let elems = &args[1..];
    if elems.is_empty() {
        return Ok(Value::Slice(slice));
    }
    let add = elems.len();
    let needed = slice.len + add;
    if slice.data.is_some() && needed <= slice.cap {
        let data = slice.data.as_ref().unwrap();
        {
            let mut b = data.borrow_mut();
            for (j, e) in elems.iter().enumerate() {
                b[slice.offset + slice.len + j] = deep_copy_value(e);
            }
        }
        return Ok(Value::Slice(SliceVal {
            data: slice.data.clone(),
            offset: slice.offset,
            len: needed,
            cap: slice.cap,
            elem_type: slice.elem_type.clone(),
        }));
    }
    let mut new_cap = if slice.cap == 0 { 1 } else { slice.cap };
    while new_cap < needed {
        new_cap = new_cap.saturating_mul(2);
        if new_cap > MAX_ALLOC {
            new_cap = needed;
            break;
        }
    }
    if needed > MAX_ALLOC {
        return Err(panic_str("runtime error: append: capacity out of range"));
    }
    new_cap = new_cap.max(needed);
    let mut backing: Vec<Value> = Vec::with_capacity(new_cap);
    for _ in 0..new_cap {
        backing.push(zero_value(&slice.elem_type));
    }
    if let Some(data) = &slice.data {
        let old = data.borrow();
        for i in 0..slice.len {
            backing[i] = old[slice.offset + i].clone();
        }
    }
    for (j, e) in elems.iter().enumerate() {
        backing[slice.len + j] = deep_copy_value(e);
    }
    Ok(Value::Slice(SliceVal {
        data: Some(Rc::new(RefCell::new(backing))),
        offset: 0,
        len: needed,
        cap: new_cap,
        elem_type: slice.elem_type.clone(),
    }))
}

fn builtin_copy(args: &[Value]) -> Result<Value, Signal> {
    if args.len() != 2 {
        return Err(fatal("copy: wrong number of arguments"));
    }
    let dst = match &args[0] {
        Value::Slice(s) => s,
        other => {
            return Err(fatal(format!(
                "copy: destination must be a slice, got {}",
                format_value(other)
            )))
        }
    };
    let src_values: Vec<Value> = match &args[1] {
        Value::Slice(s) => {
            if let Some(data) = &s.data {
                let b = data.borrow();
                (0..s.len)
                    .map(|i| deep_copy_value(&b[s.offset + i]))
                    .collect()
            } else {
                Vec::new()
            }
        }
        Value::Array(a) => a.data.borrow().iter().map(deep_copy_value).collect(),
        Value::Str(s) => s
            .as_bytes()
            .iter()
            .map(|b| Value::Uint(*b as u64, IntKind::Uint8))
            .collect(),
        Value::Nil => Vec::new(),
        other => {
            return Err(fatal(format!(
                "copy: source must be a slice, array, or string, got {}",
                format_value(other)
            )))
        }
    };
    if dst.data.is_none() {
        return Ok(Value::Int(0, IntKind::Int));
    }
    let n = dst.len.min(src_values.len());
    {
        let data = dst.data.as_ref().unwrap();
        let mut b = data.borrow_mut();
        for i in 0..n {
            b[dst.offset + i] = src_values[i].clone();
        }
    }
    Ok(Value::Int(n as i64, IntKind::Int))
}

fn builtin_delete(args: &[Value]) -> Result<Value, Signal> {
    if args.len() != 2 {
        return Err(fatal("delete: wrong number of arguments"));
    }
    match &args[0] {
        Value::Map(m) => {
            if let Some(data) = &m.data {
                let key = value_as_key(&args[1])?;
                data.borrow_mut().remove(&key);
            }
            Ok(Value::Nil)
        }
        other => Err(fatal(format!(
            "delete: first argument must be a map, got {}",
            format_value(other)
        ))),
    }
}

fn builtin_clear(args: &[Value]) -> Result<Value, Signal> {
    if args.len() != 1 {
        return Err(fatal("clear: wrong number of arguments"));
    }
    match &args[0] {
        Value::Slice(s) => {
            if let Some(data) = &s.data {
                let mut b = data.borrow_mut();
                for i in 0..s.len {
                    b[s.offset + i] = zero_value(&s.elem_type);
                }
            }
            Ok(Value::Nil)
        }
        Value::Map(m) => {
            if let Some(data) = &m.data {
                data.borrow_mut().clear();
            }
            Ok(Value::Nil)
        }
        Value::Nil => Ok(Value::Nil),
        other => Err(fatal(format!(
            "clear: unsupported argument {}",
            format_value(other)
        ))),
    }
}

fn builtin_minmax(is_max: bool, args: &[Value]) -> Result<Value, Signal> {
    if args.is_empty() {
        return Err(fatal("min/max: at least one argument required"));
    }
    let mut best = args[0].clone();
    for v in &args[1..] {
        let ord = compare_values(&best, v)?;
        let replace = if is_max {
            ord == Ordering::Less
        } else {
            ord == Ordering::Greater
        };
        if replace {
            best = v.clone();
        }
    }
    Ok(best)
}

fn builtin_range(args: &[Value]) -> Result<Value, Signal> {
    if args.len() != 2 {
        return Err(fatal("$range: wrong number of arguments"));
    }
    let idx = value_as_i64(&args[1])?;
    if idx < 0 {
        return Err(panic_str("runtime error: range index out of bounds"));
    }
    let i = idx as usize;
    match &args[0] {
        Value::Slice(s) => {
            if i < s.len {
                if let Some(data) = &s.data {
                    let elem = data.borrow()[s.offset + i].clone();
                    return Ok(Value::Tuple(vec![
                        elem,
                        Value::Int((i + 1) as i64, IntKind::Int),
                    ]));
                }
            }
            Ok(Value::Tuple(vec![
                Value::Nil,
                Value::Int((i + 1) as i64, IntKind::Int),
            ]))
        }
        Value::Array(a) => {
            let data = a.data.borrow();
            if i < data.len() {
                Ok(Value::Tuple(vec![
                    data[i].clone(),
                    Value::Int((i + 1) as i64, IntKind::Int),
                ]))
            } else {
                Ok(Value::Tuple(vec![
                    Value::Nil,
                    Value::Int((i + 1) as i64, IntKind::Int),
                ]))
            }
        }
        Value::Str(s) => {
            let bytes = s.as_bytes();
            if i >= bytes.len() {
                return Ok(Value::Tuple(vec![
                    Value::Nil,
                    Value::Int(bytes.len() as i64, IntKind::Int),
                ]));
            }
            if let Some(ch) = s[i..].chars().next() {
                let next = i + ch.len_utf8();
                Ok(Value::Tuple(vec![
                    Value::Int(ch as i64, IntKind::Int32),
                    Value::Int(next as i64, IntKind::Int),
                ]))
            } else {
                Ok(Value::Tuple(vec![
                    Value::Int(0xFFFD, IntKind::Int32),
                    Value::Int((i + 1) as i64, IntKind::Int),
                ]))
            }
        }
        Value::Nil => Ok(Value::Tuple(vec![
            Value::Nil,
            Value::Int((i + 1) as i64, IntKind::Int),
        ])),
        other => Err(fatal(format!(
            "cannot range over value {}",
            format_value(other)
        ))),
    }
}

fn builtin_bytes_conversion(args: &[Value]) -> Result<Value, Signal> {
    check_arity("[]byte", args, 1, 1)?;
    match &args[0] {
        Value::Str(s) => {
            let elems: Vec<Value> = s
                .as_bytes()
                .iter()
                .map(|b| Value::Uint(*b as u64, IntKind::Uint8))
                .collect();
            let n = elems.len();
            Ok(Value::Slice(SliceVal {
                data: Some(Rc::new(RefCell::new(elems))),
                offset: 0,
                len: n,
                cap: n,
                elem_type: "byte".to_string(),
            }))
        }
        Value::Slice(s) => Ok(Value::Slice(SliceVal {
            data: s.data.clone(),
            offset: s.offset,
            len: s.len,
            cap: s.cap,
            elem_type: "byte".to_string(),
        })),
        other => Err(fatal(format!(
            "cannot convert {} to []byte",
            format_value(other)
        ))),
    }
}

fn builtin_runes_conversion(args: &[Value]) -> Result<Value, Signal> {
    check_arity("[]rune", args, 1, 1)?;
    match &args[0] {
        Value::Str(s) => {
            let elems: Vec<Value> = s
                .chars()
                .map(|c| Value::Int(c as i64, IntKind::Int32))
                .collect();
            let n = elems.len();
            Ok(Value::Slice(SliceVal {
                data: Some(Rc::new(RefCell::new(elems))),
                offset: 0,
                len: n,
                cap: n,
                elem_type: "rune".to_string(),
            }))
        }
        Value::Slice(s) => Ok(Value::Slice(SliceVal {
            data: s.data.clone(),
            offset: s.offset,
            len: s.len,
            cap: s.cap,
            elem_type: "rune".to_string(),
        })),
        other => Err(fatal(format!(
            "cannot convert {} to []rune",
            format_value(other)
        ))),
    }
}

fn builtin_string(args: &[Value]) -> Result<Value, Signal> {
    check_arity("string", args, 1, 1)?;
    match &args[0] {
        Value::Str(s) => Ok(Value::Str(s.clone())),
        Value::Int(n, _) => Ok(Value::Str(int_to_string_char(*n as i128))),
        Value::Uint(u, _) => Ok(Value::Str(int_to_string_char(*u as i128))),
        Value::Slice(s) => {
            if s.elem_type == "rune" {
                let mut out = String::new();
                if let Some(data) = &s.data {
                    let b = data.borrow();
                    for i in 0..s.len {
                        let code = value_as_i64(&b[s.offset + i]).unwrap_or(-1);
                        out.push(char::from_u32(code as u32).unwrap_or('\u{FFFD}'));
                    }
                }
                Ok(Value::Str(out))
            } else {
                let mut bytes = Vec::new();
                if let Some(data) = &s.data {
                    let b = data.borrow();
                    for i in 0..s.len {
                        let code = value_as_i64(&b[s.offset + i]).unwrap_or(0);
                        bytes.push(code as u8);
                    }
                }
                Ok(Value::Str(String::from_utf8_lossy(&bytes).into_owned()))
            }
        }
        Value::Nil => Ok(Value::Str(String::new())),
        other => Err(fatal(format!(
            "cannot convert {} to string",
            format_value(other)
        ))),
    }
}

fn int_to_string_char(code: i128) -> String {
    if code < 0 || code > 0x10FFFF {
        return "\u{FFFD}".to_string();
    }
    char::from_u32(code as u32)
        .map(|c| c.to_string())
        .unwrap_or_else(|| "\u{FFFD}".to_string())
}

// ---------------------------------------------------------------------------
// Conversions, arithmetic and comparisons
// ---------------------------------------------------------------------------

fn mask_signed(x: i64, kind: IntKind) -> i64 {
    match kind.bits() {
        8 => (x as u8 as i8) as i64,
        16 => (x as u16 as i16) as i64,
        32 => (x as u32 as i32) as i64,
        _ => x,
    }
}

fn mask_unsigned(x: u64, kind: IntKind) -> u64 {
    match kind.bits() {
        8 => x & 0xFF,
        16 => x & 0xFFFF,
        32 => x & 0xFFFF_FFFF,
        _ => x,
    }
}

fn convert_builtin(name: &str, arg: &Value) -> Result<Value, Signal> {
    if let Some(kind) = IntKind::from_type(name) {
        let raw: u64 = match arg {
            Value::Int(n, _) => *n as u64,
            Value::Uint(u, _) => *u,
            Value::Float(f) => {
                if kind.signed() {
                    (*f as i64) as u64
                } else {
                    *f as u64
                }
            }
            Value::Bool(b) => {
                if *b {
                    1
                } else {
                    0
                }
            }
            other => {
                return Err(fatal(format!(
                    "cannot convert {} to {name}",
                    format_value(other)
                )))
            }
        };
        return if kind.signed() {
            Ok(Value::Int(mask_signed(raw as i64, kind), kind))
        } else {
            Ok(Value::Uint(mask_unsigned(raw, kind), kind))
        };
    }
    match name {
        "float64" => Ok(Value::Float(value_as_f64(arg)?)),
        "float32" => Ok(Value::Float((value_as_f64(arg)? as f32) as f64)),
        "bool" => match arg {
            Value::Bool(b) => Ok(Value::Bool(*b)),
            _ => Err(fatal("cannot convert value to bool")),
        },
        "string" => builtin_string(&[arg.clone()]),
        _ => Err(fatal(format!("unknown conversion '{name}'"))),
    }
}

fn to_i128_integer(v: &Value) -> Option<i128> {
    match v {
        Value::Int(n, _) => Some(*n as i128),
        Value::Uint(u, _) => Some(*u as i128),
        _ => None,
    }
}

fn choose_int_kind(lhs: &Value, rhs: &Value) -> IntKind {
    let lk = match lhs {
        Value::Int(_, k) | Value::Uint(_, k) => Some(*k),
        _ => None,
    };
    let rk = match rhs {
        Value::Int(_, k) | Value::Uint(_, k) => Some(*k),
        _ => None,
    };
    match (lk, rk) {
        (Some(a), Some(b)) if a == b => a,
        (Some(a), Some(b)) if a == IntKind::Int => b,
        (Some(a), Some(b)) if b == IntKind::Int => a,
        (Some(a), Some(_)) => a,
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => IntKind::Int,
    }
}

fn to_i64_for_kind(v: &Value, kind: IntKind) -> Option<i64> {
    match v {
        Value::Int(n, _) => Some(mask_signed(*n, kind)),
        Value::Uint(u, _) => Some(mask_signed(*u as i64, kind)),
        _ => None,
    }
}

fn to_u64_for_kind(v: &Value, kind: IntKind) -> Option<u64> {
    match v {
        Value::Int(n, _) => Some(mask_unsigned(*n as u64, kind)),
        Value::Uint(u, _) => Some(mask_unsigned(*u, kind)),
        _ => None,
    }
}

fn unary_value(op: &str, v: &Value) -> Result<Value, Signal> {
    match op {
        "-" => match v {
            Value::Int(n, k) => Ok(Value::Int(mask_signed(n.wrapping_neg(), *k), *k)),
            Value::Uint(u, k) => Ok(Value::Uint(mask_unsigned(u.wrapping_neg(), *k), *k)),
            Value::Float(f) => Ok(Value::Float(-f)),
            other => Err(fatal(format!(
                "invalid operand for unary '-': {}",
                format_value(other)
            ))),
        },
        "+" => match v {
            Value::Int(_, _) | Value::Uint(_, _) | Value::Float(_) => Ok(v.clone()),
            other => Err(fatal(format!(
                "invalid operand for unary '+': {}",
                format_value(other)
            ))),
        },
        "^" => match v {
            Value::Int(n, k) => Ok(Value::Int(mask_signed(!n, *k), *k)),
            Value::Uint(u, k) => Ok(Value::Uint(mask_unsigned(!u, *k), *k)),
            other => Err(fatal(format!(
                "invalid operand for unary '^': {}",
                format_value(other)
            ))),
        },
        "!" => match v {
            Value::Bool(b) => Ok(Value::Bool(!b)),
            other => Err(fatal(format!(
                "invalid operand for unary '!': {}",
                format_value(other)
            ))),
        },
        other => Err(fatal(format!("unknown unary operator '{other}'"))),
    }
}

fn binary_value(op: &str, lhs: &Value, rhs: &Value) -> Result<Value, Signal> {
    match op {
        "&&" => match (lhs, rhs) {
            (Value::Bool(a), Value::Bool(b)) => Ok(Value::Bool(*a && *b)),
            _ => Err(fatal("invalid operands for '&&'")),
        },
        "||" => match (lhs, rhs) {
            (Value::Bool(a), Value::Bool(b)) => Ok(Value::Bool(*a || *b)),
            _ => Err(fatal("invalid operands for '||'")),
        },
        "==" | "!=" | "<" | "<=" | ">" | ">=" => binary_compare(op, lhs, rhs),
        "<<" | ">>" => shift_op(op, lhs, rhs),
        "+" if matches!(lhs, Value::Str(_)) || matches!(rhs, Value::Str(_)) => match (lhs, rhs) {
            (Value::Str(a), Value::Str(b)) => Ok(Value::Str(format!("{a}{b}"))),
            _ => Err(fatal("invalid operands for string '+'")),
        },
        "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" | "&^" => numeric_binary(op, lhs, rhs),
        other => Err(fatal(format!("unknown binary operator '{other}'"))),
    }
}

fn numeric_binary(op: &str, lhs: &Value, rhs: &Value) -> Result<Value, Signal> {
    let numeric = |v: &Value| {
        matches!(
            v,
            Value::Int(_, _) | Value::Uint(_, _) | Value::Float(_)
        )
    };
    if !numeric(lhs) || !numeric(rhs) {
        return Err(fatal(format!(
            "invalid operands for '{op}': {} and {}",
            format_value(lhs),
            format_value(rhs)
        )));
    }
    if matches!(lhs, Value::Float(_)) || matches!(rhs, Value::Float(_)) {
        let a = value_as_f64(lhs)?;
        let b = value_as_f64(rhs)?;
        let out = match op {
            "+" => a + b,
            "-" => a - b,
            "*" => a * b,
            "/" => a / b,
            "%" => a % b,
            _ => return Err(fatal(format!("invalid float operator '{op}'"))),
        };
        return Ok(Value::Float(out));
    }
    let kind = choose_int_kind(lhs, rhs);
    if kind.signed() {
        let a = to_i64_for_kind(lhs, kind)
            .ok_or_else(|| fatal("numeric conversion failed"))?;
        let b = to_i64_for_kind(rhs, kind)
            .ok_or_else(|| fatal("numeric conversion failed"))?;
        let out = match op {
            "+" => a.wrapping_add(b),
            "-" => a.wrapping_sub(b),
            "*" => a.wrapping_mul(b),
            "/" => {
                if b == 0 {
                    return Err(panic_str("runtime error: integer divide by zero"));
                }
                a.wrapping_div(b)
            }
            "%" => {
                if b == 0 {
                    return Err(panic_str("runtime error: integer divide by zero"));
                }
                a.wrapping_rem(b)
            }
            "&" => a & b,
            "|" => a | b,
            "^" => a ^ b,
            "&^" => a & !b,
            _ => return Err(fatal(format!("invalid integer operator '{op}'"))),
        };
        Ok(Value::Int(mask_signed(out, kind), kind))
    } else {
        let a = to_u64_for_kind(lhs, kind)
            .ok_or_else(|| fatal("numeric conversion failed"))?;
        let b = to_u64_for_kind(rhs, kind)
            .ok_or_else(|| fatal("numeric conversion failed"))?;
        let out = match op {
            "+" => a.wrapping_add(b),
            "-" => a.wrapping_sub(b),
            "*" => a.wrapping_mul(b),
            "/" => {
                if b == 0 {
                    return Err(panic_str("runtime error: integer divide by zero"));
                }
                a / b
            }
            "%" => {
                if b == 0 {
                    return Err(panic_str("runtime error: integer divide by zero"));
                }
                a % b
            }
            "&" => a & b,
            "|" => a | b,
            "^" => a ^ b,
            "&^" => a & !b,
            _ => return Err(fatal(format!("invalid unsigned operator '{op}'"))),
        };
        Ok(Value::Uint(mask_unsigned(out, kind), kind))
    }
}

fn shift_op(op: &str, lhs: &Value, rhs: &Value) -> Result<Value, Signal> {
    let count: u64 = match rhs {
        Value::Int(n, _) => {
            if *n < 0 {
                return Err(panic_str("runtime error: negative shift count"));
            }
            *n as u64
        }
        Value::Uint(u, _) => *u,
        other => {
            return Err(fatal(format!(
                "invalid shift count {}",
                format_value(other)
            )))
        }
    };
    match lhs {
        Value::Int(n, kind) => {
            let x = mask_signed(*n, *kind);
            let bits = kind.bits();
            let out = if op == "<<" {
                if count >= bits {
                    0
                } else {
                    x.wrapping_shl(count as u32)
                }
            } else if count >= bits {
                if x < 0 { -1 } else { 0 }
            } else {
                x >> (count as u32)
            };
            Ok(Value::Int(mask_signed(out, *kind), *kind))
        }
        Value::Uint(u, kind) => {
            let x = mask_unsigned(*u, *kind);
            let bits = kind.bits();
            let out = if count >= bits {
                0
            } else if op == "<<" {
                x.wrapping_shl(count as u32)
            } else {
                x >> (count as u32)
            };
            Ok(Value::Uint(mask_unsigned(out, *kind), *kind))
        }
        other => Err(fatal(format!(
            "invalid type for shift: {}",
            format_value(other)
        ))),
    }
}

fn binary_compare(op: &str, lhs: &Value, rhs: &Value) -> Result<Value, Signal> {
    if op == "==" {
        return Ok(Value::Bool(value_eq(lhs, rhs)?));
    }
    if op == "!=" {
        return Ok(Value::Bool(!value_eq(lhs, rhs)?));
    }
    let ord = if is_numeric(lhs) && is_numeric(rhs) {
        if matches!(lhs, Value::Float(_)) || matches!(rhs, Value::Float(_)) {
            let a = value_as_f64(lhs)?;
            let b = value_as_f64(rhs)?;
            match op {
                "<" => return Ok(Value::Bool(a < b)),
                "<=" => return Ok(Value::Bool(a <= b)),
                ">" => return Ok(Value::Bool(a > b)),
                ">=" => return Ok(Value::Bool(a >= b)),
                _ => unreachable!(),
            }
        }
        let a = to_i128_integer(lhs).unwrap();
        let b = to_i128_integer(rhs).unwrap();
        a.cmp(&b)
    } else if let (Value::Str(a), Value::Str(b)) = (lhs, rhs) {
        a.cmp(b)
    } else {
        return Err(fatal(format!(
            "invalid comparison '{}' between {} and {}",
            op,
            format_value(lhs),
            format_value(rhs)
        )));
    };
    let res = match op {
        "<" => ord == Ordering::Less,
        "<=" => ord != Ordering::Greater,
        ">" => ord == Ordering::Greater,
        ">=" => ord != Ordering::Less,
        _ => unreachable!(),
    };
    Ok(Value::Bool(res))
}

fn is_numeric(v: &Value) -> bool {
    matches!(
        v,
        Value::Int(_, _) | Value::Uint(_, _) | Value::Float(_)
    )
}

fn value_eq(lhs: &Value, rhs: &Value) -> Result<bool, Signal> {
    match (lhs, rhs) {
        (Value::Nil, Value::Nil) => Ok(true),
        (Value::Bool(a), Value::Bool(b)) => Ok(a == b),
        (Value::Str(a), Value::Str(b)) => Ok(a == b),
        (Value::Int(a, _), Value::Int(b, _)) => Ok(a == b),
        (Value::Uint(a, _), Value::Uint(b, _)) => Ok(a == b),
        (Value::Int(a, _), Value::Uint(b, _)) => Ok((*a as i128) == (*b as i128)),
        (Value::Uint(a, _), Value::Int(b, _)) => Ok((*a as i128) == (*b as i128)),
        (Value::Float(a), Value::Float(b)) => Ok(a == b),
        (Value::Float(a), Value::Int(b, _)) => Ok(*a == *b as f64),
        (Value::Int(a, _), Value::Float(b)) => Ok(*a as f64 == *b),
        (Value::Float(a), Value::Uint(b, _)) => Ok(*a == *b as f64),
        (Value::Uint(a, _), Value::Float(b)) => Ok(*a as f64 == *b),
        (Value::Array(a), Value::Array(b)) => {
            let da = a.data.borrow();
            let db = b.data.borrow();
            if da.len() != db.len() {
                return Ok(false);
            }
            for i in 0..da.len() {
                if !value_eq(&da[i], &db[i])? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        (Value::Slice(s), Value::Nil) | (Value::Nil, Value::Slice(s)) => {
            Ok(s.data.is_none())
        }
        (Value::Map(m), Value::Nil) | (Value::Nil, Value::Map(m)) => Ok(m.data.is_none()),
        (Value::Slice(a), Value::Slice(b)) => {
            if a.data.is_none() && b.data.is_none() {
                return Ok(true);
            }
            match (&a.data, &b.data) {
                (Some(x), Some(y)) => Ok(Rc::ptr_eq(x, y)
                    && a.offset == b.offset
                    && a.len == b.len),
                _ => Ok(false),
            }
        }
        (Value::Map(a), Value::Map(b)) => match (&a.data, &b.data) {
            (None, None) => Ok(true),
            (Some(x), Some(y)) => Ok(Rc::ptr_eq(x, y)),
            _ => Ok(false),
        },
        (Value::Func(a), Value::Func(b)) => Ok(Rc::ptr_eq(a, b)),
        (Value::Builtin(a), Value::Builtin(b)) => Ok(a == b),
        (Value::Tuple(a), Value::Tuple(b)) => {
            if a.len() != b.len() {
                return Ok(false);
            }
            for i in 0..a.len() {
                if !value_eq(&a[i], &b[i])? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn compare_values(a: &Value, b: &Value) -> Result<Ordering, Signal> {
    if is_numeric(a) && is_numeric(b) {
        if matches!(a, Value::Float(_)) || matches!(b, Value::Float(_)) {
            let x = value_as_f64(a)?;
            let y = value_as_f64(b)?;
            return Ok(x.partial_cmp(&y).unwrap_or(Ordering::Equal));
        }
        let x = to_i128_integer(a).unwrap();
        let y = to_i128_integer(b).unwrap();
        return Ok(x.cmp(&y));
    }
    if let (Value::Str(x), Value::Str(y)) = (a, b) {
        return Ok(x.cmp(y));
    }
    Err(fatal(format!(
        "values are not comparable: {} and {}",
        format_value(a),
        format_value(b)
    )))
}

// ---------------------------------------------------------------------------
// Formatting (Go-like)
// ---------------------------------------------------------------------------

fn format_panic_value(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        other => format_value(other),
    }
}

fn format_value(v: &Value) -> String {
    match v {
        Value::Nil => "<nil>".to_string(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Value::Int(n, _) => n.to_string(),
        Value::Uint(u, _) => u.to_string(),
        Value::Float(f) => format_go_float(*f),
        Value::Str(s) => s.clone(),
        Value::Array(a) => {
            let data = a.data.borrow();
            format_seq(&data)
        }
        Value::Slice(s) => match &s.data {
            Some(data) => {
                let b = data.borrow();
                let mut elems = Vec::with_capacity(s.len);
                for i in 0..s.len {
                    elems.push(b[s.offset + i].clone());
                }
                format_seq(&elems)
            }
            None => "[]".to_string(),
        },
        Value::Map(m) => {
            let mut out = String::from("map[");
            if let Some(data) = &m.data {
                let b = data.borrow();
                let mut first = true;
                for (k, val) in b.iter() {
                    if !first {
                        out.push(' ');
                    }
                    first = false;
                    out.push_str(&format_map_key(k));
                    out.push(':');
                    out.push_str(&format_value(val));
                }
            }
            out.push(']');
            out
        }
        Value::Func(_) => "<func>".to_string(),
        Value::Builtin(name) => format!("<builtin {name}>"),
        Value::Tuple(vs) => {
            let parts: Vec<String> = vs.iter().map(format_value).collect();
            format!("({})", parts.join(", "))
        }
    }
}

fn format_seq(elems: &[Value]) -> String {
    let mut out = String::from("[");
    for (i, e) in elems.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&format_value(e));
    }
    out.push(']');
    out
}

fn format_map_key(k: &MapKey) -> String {
    match k {
        MapKey::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        MapKey::Int(n) => n.to_string(),
        MapKey::Uint(u) => u.to_string(),
        MapKey::Float(bits) => format_go_float(f64::from_bits(*bits)),
        MapKey::Str(s) => s.clone(),
    }
}

/// Mimic Go's `strconv.FormatFloat(f, 'g', -1, 64)` / fmt default `%v`.
fn format_go_float(v: f64) -> String {
    if v.is_nan() {
        return "NaN".to_string();
    }
    if v.is_infinite() {
        return if v > 0.0 { "+Inf" } else { "-Inf" }.to_string();
    }
    if v == 0.0 {
        return if v.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        };
    }
    let neg = v < 0.0;
    let abs = if neg { -v } else { v };
    let s = format!("{:e}", abs);
    let (mant, exp_str) = s.split_once('e').unwrap_or((&s, "0"));
    let exp: i32 = exp_str.parse().unwrap_or(0);
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let out = format_digits_g(digits, exp, exp < -4 || exp >= 6);
    if neg { format!("-{out}") } else { out }
}

fn format_digits_g(digits: &str, exp: i32, use_sci: bool) -> String {
    if use_sci {
        let mut m = String::new();
        let mut chars = digits.chars();
        if let Some(first) = chars.next() {
            m.push(first);
        }
        let rest: String = chars.collect();
        if !rest.is_empty() {
            m.push('.');
            m.push_str(&rest);
        }
        let sign = if exp < 0 { '-' } else { '+' };
        let ae = exp.abs();
        format!("{}e{}{:02}", m, sign, ae)
    } else if exp >= 0 {
        let int_digits = exp as usize + 1;
        if digits.len() <= int_digits {
            let mut r = digits.to_string();
            while r.len() < int_digits {
                r.push('0');
            }
            r
        } else {
            let (a, b) = digits.split_at(int_digits);
            format!("{a}.{b}")
        }
    } else {
        let zeros = (-exp - 1) as usize;
        let mut r = String::from("0.");
        for _ in 0..zeros {
            r.push('0');
        }
        r.push_str(digits);
        r
    }
}

fn format_go_g(v: f64, prec: Option<usize>) -> String {
    if v.is_nan() {
        return "NaN".to_string();
    }
    if v.is_infinite() {
        return if v > 0.0 { "+Inf" } else { "-Inf" }.to_string();
    }
    let Some(p) = prec else {
        return format_go_float(v);
    };
    let p = p.max(1);
    if v == 0.0 {
        return if v.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        };
    }
    let neg = v < 0.0;
    let abs = if neg { -v } else { v };
    let s = format!("{:.*e}", p - 1, abs);
    let (mant, exp_str) = s.split_once('e').unwrap_or((&s, "0"));
    let exp: i32 = exp_str.parse().unwrap_or(0);
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let nd = digits.len();
    let dp = exp + 1;
    let eprec = if p > nd && nd >= dp as usize { nd } else { p };
    let use_sci = exp < -4 || exp >= eprec as i32;
    let out = format_digits_g(digits, exp, use_sci);
    if neg { format!("-{out}") } else { out }
}

fn format_print_args(args: &[Value], always_spaces: bool) -> String {
    let mut out = String::new();
    if always_spaces {
        for (i, a) in args.iter().enumerate() {
            if i > 0 {
                out.push(' ');
            }
            out.push_str(&format_value(a));
        }
        out.push('\n');
    } else {
        for (i, a) in args.iter().enumerate() {
            if i > 0 {
                let prev = &args[i - 1];
                let both_nostr =
                    !matches!(prev, Value::Str(_)) && !matches!(a, Value::Str(_));
                if both_nostr {
                    out.push(' ');
                }
            }
            out.push_str(&format_value(a));
        }
    }
    out
}

fn apply_width(mut core: String, width: Option<usize>, flags: &str, numeric: bool) -> String {
    if numeric {
        if flags.contains('+') && !core.starts_with('-') && !core.starts_with('+') {
            core.insert(0, '+');
        } else if flags.contains(' ') && !core.starts_with('-') && !core.starts_with('+') {
            core.insert(0, ' ');
        }
    }
    if let Some(w) = width {
        let len = core.chars().count();
        if len < w {
            let pad = w - len;
            if flags.contains('-') {
                for _ in 0..pad {
                    core.push(' ');
                }
            } else if flags.contains('0') && numeric {
                let mut out = String::new();
                let mut chars = core.chars().peekable();
                if let Some(&c) = chars.peek() {
                    if c == '-' || c == '+' || c == ' ' {
                        out.push(c);
                        chars.next();
                    }
                }
                for _ in 0..pad {
                    out.push('0');
                }
                out.extend(chars);
                core = out;
            } else {
                let mut out = String::new();
                for _ in 0..pad {
                    out.push(' ');
                }
                out.push_str(&core);
                core = out;
            }
        }
    }
    core
}

fn format_printf(fmt: &str, args: &[Value]) -> String {
    let mut out = String::new();
    let mut chars = fmt.chars().peekable();
    let mut arg_idx = 0usize;
    while let Some(ch) = chars.next() {
        if ch != '%' {
            out.push(ch);
            continue;
        }
        let mut flags = String::new();
        while let Some(&c) = chars.peek() {
            if "+#- 0".contains(c) {
                flags.push(c);
                chars.next();
            } else {
                break;
            }
        }
        let mut width_s = String::new();
        while let Some(&c) = chars.peek() {
            if c.is_ascii_digit() {
                width_s.push(c);
                chars.next();
            } else {
                break;
            }
        }
        let width: Option<usize> = if width_s.is_empty() {
            None
        } else {
            width_s.parse().ok()
        };
        let mut prec: Option<usize> = None;
        if let Some(&'.') = chars.peek() {
            chars.next();
            let mut p = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_ascii_digit() {
                    p.push(c);
                    chars.next();
                } else {
                    break;
                }
            }
            prec = Some(p.parse().unwrap_or(0));
        }
        let verb = match chars.next() {
            Some(c) => c,
            None => {
                out.push('%');
                break;
            }
        };
        if verb == '%' {
            out.push('%');
            continue;
        }
        let arg = if arg_idx < args.len() {
            let a = &args[arg_idx];
            arg_idx += 1;
            Some(a)
        } else {
            None
        };
        let Some(arg) = arg else {
            out.push_str(&format!("%!{verb}(MISSING)"));
            continue;
        };
        let core = match verb {
            'v' => {
                let s = format_value(arg);
                out.push_str(&apply_width(s, width, &flags, false));
                continue;
            }
            'T' => {
                let s = go_type_name(arg);
                out.push_str(&apply_width(s, width, &flags, false));
                continue;
            }
            't' => {
                let s = match arg {
                    Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
                    other => format_value(other),
                };
                out.push_str(&apply_width(s, width, &flags, false));
                continue;
            }
            's' => {
                let s = match arg {
                    Value::Str(x) => x.clone(),
                    Value::Slice(sl) if sl.elem_type == "byte" || sl.elem_type == "uint8" => {
                        let mut b = Vec::new();
                        if let Some(d) = &sl.data {
                            let br = d.borrow();
                            for i in 0..sl.len {
                                b.push(value_as_i64(&br[sl.offset + i]).unwrap_or(0) as u8);
                            }
                        }
                        String::from_utf8_lossy(&b).into_owned()
                    }
                    other => format_value(other),
                };
                out.push_str(&apply_width(s, width, &flags, false));
                continue;
            }
            'd' | 'x' | 'X' | 'o' | 'b' | 'c' | 'U' => {
                let (neg, mag): (bool, u128) = match arg {
                    Value::Int(n, _) => {
                        if *n < 0 {
                            (true, n.unsigned_abs() as u128)
                        } else {
                            (false, *n as u128)
                        }
                    }
                    Value::Uint(u, _) => (false, *u as u128),
                    _ => {
                        let s = format!("%!{verb}({})", format_value(arg));
                        out.push_str(&s);
                        continue;
                    }
                };
                let mut core = match verb {
                    'd' => {
                        let mut s = mag.to_string();
                        if neg {
                            s.insert(0, '-');
                        }
                        s
                    }
                    'x' | 'X' => {
                        let mut s = if verb == 'x' {
                            format!("{:x}", mag)
                        } else {
                            format!("{:X}", mag)
                        };
                        if flags.contains('#') {
                            s.insert_str(0, if verb == 'x' { "0x" } else { "0X" });
                        }
                        if neg {
                            s.insert(0, '-');
                        }
                        s
                    }
                    'o' => {
                        let mut s = format!("{:o}", mag);
                        if flags.contains('#') {
                            s.insert(0, '0');
                        }
                        if neg {
                            s.insert(0, '-');
                        }
                        s
                    }
                    'b' => {
                        let mut s = format!("{:b}", mag);
                        if flags.contains('#') {
                            s.insert_str(0, "0b");
                        }
                        if neg {
                            s.insert(0, '-');
                        }
                        s
                    }
                    'c' => char::from_u32(mag as u32)
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| "\u{FFFD}".to_string()),
                    'U' => format!("U+{:04X}", mag as u32),
                    _ => unreachable!(),
                };
                if neg && verb == 'c' || neg && verb == 'U' {
                    core = format!("\u{FFFD}");
                }
                format!("{}", apply_width(core, width, &flags, true))
            }
            'q' => {
                let s = match arg {
                    Value::Str(x) => go_quote_str(x),
                    Value::Int(n, _) => go_quote_rune(*n as i128),
                    Value::Uint(u, _) => go_quote_rune(*u as i128),
                    other => format_value(other),
                };
                out.push_str(&apply_width(s, width, &flags, false));
                continue;
            }
            'f' | 'F' | 'e' | 'E' | 'g' | 'G' => {
                let f = match arg {
                    Value::Float(x) => *x,
                    Value::Int(n, _) => *n as f64,
                    Value::Uint(u, _) => *u as f64,
                    other => {
                        let s = format!("%!{verb}({})", format_value(other));
                        out.push_str(&s);
                        continue;
                    }
                };
                let core = if f.is_nan() {
                    "NaN".to_string()
                } else if f.is_infinite() {
                    if f > 0.0 { "+Inf" } else { "-Inf" }.to_string()
                } else {
                    match verb {
                        'f' | 'F' => format!("{:.*}", prec.unwrap_or(6), f),
                        'e' | 'E' => {
                            let s = format!("{:.*e}", prec.unwrap_or(6), f);
                            let s = normalize_rust_exp(&s);
                            if verb == 'E' { s.to_uppercase() } else { s }
                        }
                        'g' | 'G' => {
                            let s = format_go_g(f, prec);
                            if verb == 'G' { s.to_uppercase() } else { s }
                        }
                        _ => unreachable!(),
                    }
                };
                format!("{}", apply_width(core, width, &flags, true))
            }
            other => {
                out.push_str(&format!("%!{other}({})", format_value(arg)));
                continue;
            }
        };
        out.push_str(&core);
    }
    out
}

fn normalize_rust_exp(s: &str) -> String {
    if let Some((mant, exp)) = s.split_once('e') {
        let e: i32 = exp.parse().unwrap_or(0);
        let sign = if e < 0 { '-' } else { '+' };
        format!("{}e{}{:02}", mant, sign, e.abs())
    } else {
        s.to_string()
    }
}

fn go_type_name(v: &Value) -> String {
    match v {
        Value::Nil => "<nil>".to_string(),
        Value::Bool(_) => "bool".to_string(),
        Value::Int(_, k) => match k {
            IntKind::Int => "int",
            IntKind::Int8 => "int8",
            IntKind::Int16 => "int16",
            IntKind::Int32 => "int32",
            IntKind::Int64 => "int64",
            _ => "int",
        }
        .to_string(),
        Value::Uint(_, k) => match k {
            IntKind::Uint => "uint",
            IntKind::Uint8 => "uint8",
            IntKind::Uint16 => "uint16",
            IntKind::Uint32 => "uint32",
            IntKind::Uint64 => "uint64",
            IntKind::Uintptr => "uintptr",
            _ => "uint",
        }
        .to_string(),
        Value::Float(_) => "float64".to_string(),
        Value::Str(_) => "string".to_string(),
        Value::Array(_) => "array".to_string(),
        Value::Slice(_) => "[]interface {}".to_string(),
        Value::Map(_) => "map".to_string(),
        Value::Func(_) => "func()".to_string(),
        Value::Builtin(_) => "func()".to_string(),
        Value::Tuple(_) => "tuple".to_string(),
    }
}

fn go_quote_str(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\u{07}' => out.push_str("\\a"),
            '\u{0B}' => out.push_str("\\v"),
            c if (c as u32) < 0x20 || (c as u32) == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn go_quote_rune(code: i128) -> String {
    let ch = if code < 0 || code > 0x10FFFF {
        '\u{FFFD}'
    } else {
        char::from_u32(code as u32).unwrap_or('\u{FFFD}')
    };
    let inner = match ch {
        '\'' => "\\'".to_string(),
        '\\' => "\\\\".to_string(),
        '\n' => "\\n".to_string(),
        '\r' => "\\r".to_string(),
        '\t' => "\\t".to_string(),
        c if (c as u32) < 0x20 || (c as u32) == 0x7f => {
            format!("\\x{:02x}", c as u32)
        }
        c => c.to_string(),
    };
    format!("'{inner}'")
}

fn format_int_base(n: i128, base: u32) -> String {
    if base < 2 || base > 36 {
        return format!("{n}");
    }
    let neg = n < 0;
    let mut x = n.unsigned_abs();
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut buf = Vec::new();
    if x == 0 {
        buf.push(b'0');
    }
    while x > 0 {
        buf.push(digits[(x % base as u128) as usize]);
        x /= base as u128;
    }
    if neg {
        buf.push(b'-');
    }
    buf.reverse();
    String::from_utf8(buf).unwrap()
}

// ---------------------------------------------------------------------------
// Strings package helper adapters
// ---------------------------------------------------------------------------

fn str1(args: Vec<Value>, f: fn(&str) -> String) -> Result<Value, Signal> {
    if args.len() != 1 {
        return Err(fatal("strings function expects 1 argument"));
    }
    let s = value_as_str(&args[0])?;
    Ok(Value::Str(f(&s)))
}

fn check_arity(name: &str, args: &[Value], min: usize, max: usize) -> Result<(), Signal> {
    if args.len() < min || args.len() > max {
        return Err(fatal(format!(
            "wrong number of arguments to {name}: got {} (arity mismatch)",
            args.len()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
