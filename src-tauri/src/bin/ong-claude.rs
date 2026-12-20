include!("../agent_main.rs");

fn main() {
    run_wrapper(codex::CLAUDE_WRAPPER_FLAG, system::services);
}
