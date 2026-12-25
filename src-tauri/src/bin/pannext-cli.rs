fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(pannext_lib::ai::cli::run_cli(&argv));
}
