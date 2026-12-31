use crate::ir::Program;

/// Execute a compiled rgo program and return its combined textual output.
///
/// Runtime panics, invalid bytecode and resource limits are reported as
/// ordinary `Err` values so callers never have to deal with host panics.
pub fn run(_program: &Program) -> Result<String, String> {
    Err("runtime not implemented yet".to_string())
}

#[cfg(test)]
mod tests;
