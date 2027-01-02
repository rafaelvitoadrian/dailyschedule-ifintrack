#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dailyschedule::cli().await
}
