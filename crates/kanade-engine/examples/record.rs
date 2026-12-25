//! Records what the computer plays for a second and says how much arrived. Nothing is kept.
use kanade_engine::{NoPlugins, Player, Recorder, devices};

fn main() -> kanade_core::Result<()> {
    // Something must be playing, even if it is silence, or nothing arrives.
    let player = Player::open(Box::new(NoPlugins), &Default::default())?;
    let r = Recorder::start(Some(devices::COMPUTER))?;
    std::thread::sleep(std::time::Duration::from_secs(1));
    println!("Heard {} at {} Hz while playing on {}", r.device, r.rate, player.device);
    println!("{:.2} s arrived in 1 s", r.finish()?.seconds());
    Ok(())
}
