//! A very small VST2 instrument and effect, to test the host with: one sine for each key, and one knob.
use kanade_vst2::abi::*;
use std::ffi::c_void;

struct Tiny {
    host: HostCallback,
    effect: *mut Effect,
    rate: f32,
    level: f32,
    /// Semitones up or down.
    wheel: f32,
    /// Strength and angle of each key.
    keys: [(f32, f32); 128],
    chunk: Vec<u8>,
    shell: bool,
}

unsafe fn put(to: *mut c_void, text: &str) -> isize {
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), to.cast(), text.len());
        *to.cast::<u8>().add(text.len()) = 0;
    }
    1
}

unsafe extern "C" fn dispatch(e: *mut Effect, what: i32, index: i32, value: isize, ptr: *mut c_void, opt: f32) -> isize {
    unsafe {
        let me = &mut *((*e).object as *mut Tiny);
        match what {
            ask::CLOSE => {
                drop(Box::from_raw((*e).object as *mut Tiny));
                drop(Box::from_raw(e));
                0
            }
            ask::PARAM_NAME => put(ptr, "Level"),
            ask::PARAM_LABEL => put(ptr, "%"),
            ask::PARAM_DISPLAY => put(ptr, &format!("{:.0}", me.level * 100.0)),
            ask::CAN_AUTOMATE => 1,
            ask::SAMPLE_RATE => { me.rate = opt; 0 }
            ask::EFFECT_NAME => put(ptr, if me.shell { "Shell" } else { "Tiny" }),
            ask::VENDOR => put(ptr, "Kanade tests"),
            ask::VENDOR_VERSION => 7,
            ask::CATEGORY => if me.shell { SHELL } else { SYNTH },
            ask::NEXT_IN_SHELL => { put(ptr, "Tiny"); 0x54696e79 }
            ask::GET_CHUNK => {
                me.chunk = me.level.to_le_bytes().to_vec();
                *(ptr as *mut *const u8) = me.chunk.as_ptr();
                me.chunk.len() as isize
            }
            ask::SET_CHUNK if value == 4 => {
                me.level = f32::from_le_bytes(*(ptr as *const [u8; 4]));
                1
            }
            ask::EVENTS => {
                let list = &*(ptr as *const Events);
                for m in &list.list[..list.count as usize] {
                    let [kind, a, b, _] = (**m).data;
                    match kind & 0xF0 {
                        0x90 => me.keys[a as usize] = (b as f32 / 127.0, 0.0),
                        0x80 => me.keys[a as usize].0 = 0.0,
                        0xE0 => me.wheel = ((a as i32 | (b as i32) << 7) - 8192) as f32 / 8192.0 * 2.0,
                        _ => {}
                    }
                }
                let _ = index;
                1
            }
            _ => 0,
        }
    }
}

unsafe extern "C" fn set(e: *mut Effect, _: i32, v: f32) {
    unsafe {
        let me = &mut *((*e).object as *mut Tiny);
        me.level = v;
        // Many plugins tell the host about every change, also about its own.
        (me.host)(me.effect, tell::AUTOMATE, 0, 0, std::ptr::null_mut(), v);
    }
}
unsafe extern "C" fn get(e: *mut Effect, _: i32) -> f32 {
    unsafe { (*((*e).object as *mut Tiny)).level }
}

unsafe extern "C" fn process(e: *mut Effect, ins: *const *mut f32, outs: *const *mut f32, n: i32) {
    unsafe {
        let me = &mut *((*e).object as *mut Tiny);
        let time = (me.host)(e, tell::TIME, 0, 0, std::ptr::null_mut(), 0.0) as *const Time;
        // Sounds only when the host tells it the time.
        if time.is_null() || (*time).tempo <= 0.0 { return }
        for i in 0..n as usize {
            let mut x = 0.0;
            for (k, (strength, angle)) in me.keys.iter_mut().enumerate().filter(|k| k.1.0 > 0.0) {
                x += *strength * angle.sin();
                *angle = (*angle + std::f32::consts::TAU * 440.0 * 2f32.powf((k as f32 + me.wheel - 69.0) / 12.0) / me.rate) % std::f32::consts::TAU;
            }
            for c in 0..2 { *(*outs.add(c)).add(i) = (*(*ins.add(c)).add(i) + x) * me.level }
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn VSTPluginMain(host: HostCallback) -> *mut Effect {
    unsafe {
        if host(std::ptr::null_mut(), tell::VERSION, 0, 0, std::ptr::null_mut(), 0.0) < 2400 { return std::ptr::null_mut() }
        let shell = host(std::ptr::null_mut(), tell::CURRENT_ID, 0, 0, std::ptr::null_mut(), 0.0) == 0;
        let me = Box::into_raw(Box::new(Tiny { host, effect: std::ptr::null_mut(), rate: 44100.0, level: 0.5, wheel: 0.0, keys: [(0.0, 0.0); 128], chunk: vec![], shell }));
        let e = Box::into_raw(Box::new(Effect {
            magic: MAGIC, dispatcher: Some(dispatch), process_adding: None, set_parameter: Some(set), get_parameter: Some(get),
            programs: 1, params: 1, inputs: 2, outputs: 2, flags: flag::REPLACING | flag::CHUNKS | flag::SYNTH, host_1: 0, host_2: 0,
            delay: 32, real_qualities: 0, off_qualities: 0, io_ratio: 1.0, object: me.cast(), user: std::ptr::null_mut(),
            id: if shell { 1 } else { 0x54696e79 }, version: 1, process: Some(process), process_double: std::ptr::null_mut(), future: [0; 56],
        }));
        (*me).effect = e;
        e
    }
}
