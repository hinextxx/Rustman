fn main() {
    if let Err(error) = rustman_script::run_worker_stdio() {
        eprintln!("Rustman script worker failed: {error}");
        std::process::exit(1);
    }
}
