pub mod ir;
mod compiler;
mod runtime;
mod types;

pub use compiler::compile;
pub use runtime::run;
