fn main() -> std::io::Result<()> {
    let config_path = orbit_core::config::Config::default_path();
    let config = orbit_core::config::Config::load_or_default(&config_path)?;

    println!(
        "orbit-core {} starting, pid {}",
        orbit_core::server::VERSION,
        std::process::id()
    );
    println!(
        "config: {} (log_level={})",
        config_path.display(),
        config.log_level
    );
    println!("listening on '{}'", orbit_ipc::PIPE_NAME);

    orbit_core::server::run(orbit_ipc::PIPE_NAME, &config)
}
