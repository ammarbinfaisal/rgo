pub mod ir;

use ir::Program;

pub fn compile(_source: &str) -> Result<Program, String> {
    Err("compiler not implemented yet".to_string())
}

pub fn run(_program: &Program) -> Result<String, String> {
    Err("runtime not implemented yet".to_string())
}
