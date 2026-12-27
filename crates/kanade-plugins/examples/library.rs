//! Lists the installed plugins by kind.
fn main() {
    let mut l = kanade_plugins::library(&[], true);
    l.sort_by_key(|x| (x.instrument != Some(true), x.group));
    for x in l {
        println!("{:12} {:20} {}", match x.instrument { Some(true) => "instrument", Some(false) => "effect", None => "?" }, x.group, x.name);
    }
}
