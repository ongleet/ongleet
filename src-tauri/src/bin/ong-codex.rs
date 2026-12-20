include!("../agent_main.rs");

fn main() {
    run_wrapper(codex::WRAPPER_FLAG, system::services);
}
