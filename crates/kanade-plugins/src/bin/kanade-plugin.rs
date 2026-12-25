//! Started by Kanade once for each plugin. Not meant to be run by hand.
fn main() {
    #[cfg(windows)]
    if let Some(name) = std::env::args().nth(1) {
        kanade_plugins::server::run(&name);
    }
    eprintln!("Kanade starts this program by itself when a song uses a plugin.");
}
