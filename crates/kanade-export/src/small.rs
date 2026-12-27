//! MP3 and AAC, the same on every system.

use kanade_core::{Error, Result, fail};
use kanade_engine::render::Stereo;

/// Left and right in turns. What is too loud for a file is cut, as in the other formats.
fn turns(sound: &Stereo) -> Vec<f32> {
    sound[0].iter().zip(&sound[1]).flat_map(|(l, r)| [l.clamp(-1.0, 1.0), r.clamp(-1.0, 1.0)]).collect()
}

pub fn mp3(sound: &Stereo, rate: u32, kbps: u32) -> Result<Vec<u8>> {
    if ![32000, 44100, 48000].contains(&rate) { return fail(format!("{rate} Hz is not possible for MP3. Use 44100 or 48000")) }
    let mut e = rusty_mp3::Mp3Encoder::new(rusty_mp3::Mp3EncoderConfig { bitrate_kbps: kbps, vbr_quality: None });
    e.push_pcm_f32(&turns(sound), 2, rate).map_err(|e| Error(format!("{e}")))?;
    e.finish();
    let mut out = vec![];
    while let Ok(p) = e.next_packet() { out.extend(p) }
    Ok(out)
}

/// AAC in an MP4 file, or `bare`, as files that end in .aac are.
pub fn aac(sound: &Stereo, rate: u32, kbps: u32, bare: bool) -> Result<Vec<u8>> {
    let bad = |e: ruaac::EncodeError| Error(format!("{rate} Hz with {kbps} kbit/s is not possible for AAC: {e}. Use 44100 or 48000"));
    let mut e = ruaac::AacEncoder::new(&ruaac::EncoderOptions::new(rate, 2).bitrate(kbps * 1000)).map_err(bad)?;
    let config = e.config().to_bytes();
    let (mut packets, mut one, mut block) = (vec![], vec![], vec![0.0; 2 * PACKET as usize]);
    for at in (0..sound[0].len()).step_by(PACKET as usize) {
        for (side, to) in sound.iter().zip(block.chunks_mut(PACKET as usize)) {
            to.iter_mut().enumerate().for_each(|(i, x)| *x = side.get(at + i).map_or(0.0, |x| x.clamp(-1.0, 1.0)));
        }
        if e.encode(&block, &mut one).map_err(bad)? { packets.push(one.clone()) }
    }
    while e.finish(&mut one).map_err(bad)? { packets.push(one.clone()) }
    if bare { return Ok(packets.iter().flat_map(|p| [&adts(&config, p.len())[..], p].concat()).collect()) }
    Ok(mp4(&packets, &config, rate, e.priming() as u32, sound[0].len() as u32))
}

/// What stands before each packet in a bare file: the kind of sound, taken from `config`, and how long the packet is.
fn adts(config: &[u8], long: usize) -> [u8; 7] {
    let (kind, rate, sides) = (config[0] >> 3, (config[0] & 7) << 1 | config[1] >> 7, config[1] >> 3 & 15);
    let n = long + 7;
    [0xff, 0xf1, (kind - 1) << 6 | rate << 2 | sides >> 2, (sides & 3) << 6 | (n >> 11) as u8, (n >> 3) as u8, (n as u8 & 7) << 5 | 0x1f, 0xfc]
}

/// Samples in a packet of AAC.
const PACKET: u32 = 1024;
/// Packets that lie together. Players jump to the beginning of such a group, about a second long.
const GROUP: usize = 43;

/// One track of AAC. `before` samples come before the sound, which is `long`; players leave out the rest.
fn mp4(packets: &[Vec<u8>], config: &[u8], rate: u32, before: u32, long: u32) -> Vec<u8> {
    fn part(name: &[u8; 4], inside: &[&[u8]]) -> Vec<u8> {
        let size = 8 + inside.iter().map(|x| x.len()).sum::<usize>();
        [&(size as u32).to_be_bytes()[..], name].into_iter().chain(inside.iter().copied()).flatten().copied().collect()
    }
    /// Whole numbers of 32 bits, as nearly everything in these files is.
    fn n(x: &[u32]) -> Vec<u8> {
        x.iter().flat_map(|x| x.to_be_bytes()).collect()
    }
    /// A length of its own before each piece of the description of the sound.
    fn piece(tag: u8, inside: &[u8]) -> Vec<u8> {
        [&[tag, inside.len() as u8][..], inside].concat()
    }
    let all = packets.len() as u32 * PACKET;
    let bytes: usize = packets.iter().map(Vec::len).sum();
    let speed = (bytes as u64 * 8 * rate as u64 / all.max(1) as u64) as u32;
    let straight = n(&[0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000]);

    let how = piece(4, &[&[0x40, 0x15, 0, 0x18, 0][..], &n(&[speed, speed]), &piece(5, config)].concat());
    let esds = part(b"esds", &[&n(&[0]), &piece(3, &[&[0, 1, 0][..], &how, &piece(6, &[2])].concat())]);
    let mp4a = part(b"mp4a", &[&n(&[0, 1, 0, 0, 0x2_0010, 0, if rate < 0x10000 { rate << 16 } else { 0 }]), &esds]);
    let groups = packets.len().div_ceil(GROUP);
    let last = packets.len() - (groups.max(1) - 1) * GROUP;
    let shape = if last == GROUP || groups == 1 { n(&[0, 1, 1, last as u32, 1]) } else { n(&[0, 2, 1, GROUP as u32, 1, groups as u32, last as u32, 1]) };
    let head = |first: u32| {
        let mut at = first;
        let places: Vec<u32> = packets.chunks(GROUP).map(|g| { let x = at; at += g.iter().map(|p| p.len() as u32).sum::<u32>(); x }).collect();
        let stbl = part(b"stbl", &[
            &part(b"stsd", &[&n(&[0, 1]), &mp4a]),
            &part(b"stts", &[&n(&[0, 1, packets.len() as u32, PACKET])]),
            &part(b"stsc", &[&shape]),
            &part(b"stsz", &[&n(&[0, 0, packets.len() as u32]), &n(&packets.iter().map(|p| p.len() as u32).collect::<Vec<_>>())]),
            &part(b"stco", &[&n(&[0, places.len() as u32]), &n(&places)]),
        ]);
        let minf = part(b"minf", &[&part(b"smhd", &[&n(&[0, 0])]), &part(b"dinf", &[&part(b"dref", &[&n(&[0, 1]), &part(b"url ", &[&n(&[1])])])]), &stbl]);
        // 0x55C4 stands for "no language".
        let mdia = part(b"mdia", &[&part(b"mdhd", &[&n(&[0, 0, 0, rate, all, 0x55C4_0000])]), &part(b"hdlr", &[&n(&[0, 0]), b"soun", &n(&[0, 0, 0]), b"Kanade\0"]), &minf]);
        let trak = part(b"trak", &[
            &part(b"tkhd", &[&n(&[7, 0, 0, 1, 0, long, 0, 0, 0, 0x0100_0000]), &straight, &n(&[0, 0])]),
            &part(b"edts", &[&part(b"elst", &[&n(&[0, 1, long, before, 0x10000])])]),
            &mdia,
        ]);
        let moov = part(b"moov", &[&part(b"mvhd", &[&n(&[0, 0, 0, rate, long, 0x10000, 0x0100_0000, 0, 0]), &straight, &n(&[0, 0, 0, 0, 0, 0, 2])]), &trak]);
        [part(b"ftyp", &[b"M4A ", &n(&[0]), b"M4A mp42isom"]), moov].concat()
    };
    // Its size does not depend on where the sound begins.
    let first = head(0).len() as u32 + 8;
    let mut out = head(first);
    out.extend((bytes as u32 + 8).to_be_bytes());
    out.extend(b"mdat");
    packets.iter().for_each(|p| out.extend(p));
    out
}
