fn main() -> std::process::ExitCode {
    match axvora_harness::cli::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("harness: {error}");
            std::process::ExitCode::from(error.exit_code() as u8)
        }
    }
}
