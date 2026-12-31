pub mod ir;
mod compiler;
mod runtime;

pub use compiler::compile;
pub use runtime::run;
