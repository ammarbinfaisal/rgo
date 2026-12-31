use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Program {
    pub functions: BTreeMap<String, Function>,
    pub init: Vec<Instr>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Function {
    pub params: Vec<String>,
    pub results: Vec<(String, String)>,
    pub code: Vec<Instr>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Instr {
    Push(Literal),
    Load(String),
    Zero(String),
    Unary(String),
    Binary(String),
    Jump(usize),
    JumpFalse(usize),
    Enter,
    Leave,
    Bind(Vec<String>, bool),
    StoreIndex,
    Call(usize),
    Defer(usize),
    Return(usize),
    Drop,
    List(String, usize),
    Slice,
    Index,
    Closure(Function),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Literal {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Nil,
}
