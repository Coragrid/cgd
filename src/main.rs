#[tokio::main]
async fn main() -> std::process::ExitCode {
    cgd::entrypoint().await
}
