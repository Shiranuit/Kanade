//! Makes the instruments of a free collection, as the window does after the user has agreed, for instance for the tests that need them:
//! cargo run --release -p kanade-studio --example collect -- <home of Kanade> vsco-2-ce [its archive, if it is here already]
use std::path::Path;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [home, name, file @ ..] = &args[..] else { return eprintln!("Give the home of Kanade, the name of a collection and maybe its archive") };
    let studio = kanade_studio::Studio::new(Path::new(home));
    let start = Instant::now();
    match studio.fetch_source(name, file.first().map(Path::new), &kanade_core::Author::User) {
        Ok(l) => println!("{} instruments in {:.0} s, in {}: {}", l.len(), start.elapsed().as_secs_f32(), studio.instruments.display(), l.join(", ")),
        Err(e) => { eprintln!("{e}"); std::process::exit(1) }
    }
}
