fn main() {
    if let Err(message) = ongleet::serve(ongleet::system::services()) {
        eprintln!("{message}");
        std::process::exit(1);
    }
}
