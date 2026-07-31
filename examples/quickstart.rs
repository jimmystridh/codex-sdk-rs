use codex_sdk_rs::{Codex, Result};

fn main() -> Result<()> {
    let codex = Codex::with_defaults()?;
    let thread = codex.thread_start()?;
    let result = thread.run("Explain this repository in three bullets.")?;
    println!("{}", result.final_response.unwrap_or_default());
    codex.close()
}
