include!("../agent_main.rs");

fn main() {
    run_wrapper(codex::OPENCODE_WRAPPER_FLAG, system::services);
}
