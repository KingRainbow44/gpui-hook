#[cfg(windows)]
mod inject;

#[cfg(windows)]
fn main() {
    if let Err(e) = inject::run() {
        eprintln!("injector: {e:#}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    println!("windows only");
}
