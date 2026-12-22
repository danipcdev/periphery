use clap::Parser;
use periphery::backend::hid::HidBackend;
use periphery::backend::service::collect_snapshot_once;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "periphery",
    version,
    about = "Wireless peripheral battery monitor"
)]
struct Cli {
    /// Print detected devices and battery levels to stdout and exit.
    #[arg(long)]
    list: bool,

    /// Inspect raw HID interfaces for supported/known 2.4 GHz receivers and exit.
    #[arg(long)]
    probe: bool,
}

fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();

    let cli = Cli::parse();
    if cli.probe {
        let report = HidBackend::new().probe_report();
        print!("{report}");
        return Ok(());
    }

    if cli.list {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let snapshot = rt.block_on(collect_snapshot_once());
        print_device_table(&snapshot);
        return Ok(());
    }

    println!("Periphery UI bootstrap (coming in Milestone 6)");
    Ok(())
}

fn print_device_table(snapshot: &periphery::domain::DeviceSnapshot) {
    if snapshot.devices.is_empty() {
        println!("No wireless peripherals detected.");
    } else {
        for dev in &snapshot.devices {
            let status = if dev.connected {
                "connected"
            } else {
                "standby"
            };
            let note = dev
                .note
                .as_deref()
                .map(|n| format!(" ({n})"))
                .unwrap_or_default();
            println!(
                "{} {:<28} {:<10} {:<10} {}{}",
                dev.category.glyph(),
                dev.name,
                dev.connection.short_label(),
                status,
                dev.battery.format_summary(),
                note
            );
        }
    }
    for warning in &snapshot.warnings {
        eprintln!("warning: {warning}");
    }
}
