use std::io::{self, Write};

fn main() {
    let _ = writeln!(io::stdout(), "pathway {}", pathway_core::VERSION);
}
