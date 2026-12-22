use clap::Parser;

#[derive(Debug, Parser)]
#[command(name = "periphery", version, about = "Wireless peripheral battery monitor")]
struct Cli {
    /// Print detected devices and battery levels to stdout and exit.
    #[arg(long)]
    list: bool,

    /// Inspect raw HID interfaces for supported/known 2.4 GHz receivers and exit.
    #[arg(long)]
    probe: bool,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    if cli.list {
        println!("Periphery CLI list mode (not implemented yet)");
        return Ok(());
    }
    if cli.probe {
        println!("Periphery HID probe mode (not implemented yet)");
        return Ok(());
    }
    println!("Periphery UI bootstrap (not implemented yet)");
    Ok(())
}
