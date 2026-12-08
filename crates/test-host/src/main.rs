#[cfg(windows)]
mod dx11;
#[cfg(windows)]
mod dx12;
#[cfg(windows)]
mod host;
#[cfg(windows)]
mod poke;

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.split_first() {
        Some((verb, rest)) if verb == "poke" => poke::run(rest),
        _ => host::run(),
    };
    if let Err(e) = result {
        eprintln!("test-host: {e:#}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    println!("windows only");
}
