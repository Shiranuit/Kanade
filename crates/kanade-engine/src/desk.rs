//! The other side of an extension: its panel. It runs apart from the sound, in its own time, and may ask Kanade for things.
//!
//! What such a program exports, besides `memory` and `about`:
//! - `room(bytes: i32) -> i32`: a place for a text of that many bytes
//! - `event(bytes: i32)`: something has happened, told as JSON in that place
//!
//! and what it may import, from `kanade`:
//! - `send(at: i32, bytes: i32)`: puts data beside the next question, such as what a file is to hold
//! - `ask(at: i32, bytes: i32) -> i32`: asks for something, in JSON. Gives the length of the answer, or -1 - length of why not
//! - `take(at: i32)`: copies that answer to a place of its choice
//!
//! What it asks for is decided and done by whoever opened it. Nothing else can be reached.

use kanade_core::{Error, Result, fail};
use serde_json::Value;
use wasmtime::{Caller, Extern, Func, ImportType, Memory, Store, StoreLimits, TypedFunc};

use crate::extension::{Open, bad};

/// Steps for one event, not counting the time it waits for answers.
const EVENT: u64 = 4_000_000_000;
/// The most that goes in or out at once.
const MOST: usize = 32 << 20;

/// Answers what an extension asks: a question, and the data sent with it.
pub type Host = Box<dyn FnMut(Value, Vec<u8>) -> Result<Vec<u8>> + Send>;

pub(crate) struct Inside {
    limits: StoreLimits,
    host: Option<Host>,
    sent: Vec<u8>,
    answer: Vec<u8>,
}

pub struct Desk {
    store: Store<Inside>,
    memory: Memory,
    room: TypedFunc<i32, i32>,
    event: TypedFunc<i32, ()>,
}

/// The names an extension may import, and nothing else.
pub(crate) fn known(i: &ImportType) -> bool {
    i.module() == "kanade" && matches!(i.name(), "ask" | "send" | "take")
}

fn memory(c: &mut Caller<'_, Inside>) -> wasmtime::Result<Memory> {
    match c.get_export("memory") { Some(Extern::Memory(m)) => Ok(m), _ => Err(wasmtime::Error::msg("it does not export `memory`")) }
}
fn read(c: &mut Caller<'_, Inside>, at: i32, bytes: i32) -> wasmtime::Result<Vec<u8>> {
    let (at, n) = (at as u32 as usize, bytes as u32 as usize);
    if n > MOST { return Err(wasmtime::Error::msg("it sends too much at once")) }
    let m = memory(c)?;
    m.data(&*c).get(at..at.saturating_add(n)).map(<[u8]>::to_vec).ok_or_else(|| wasmtime::Error::msg("it names a place outside its memory"))
}

fn import(store: &mut Store<Inside>, i: &ImportType) -> Extern {
    match i.name() {
        "send" => Func::wrap(store, |mut c: Caller<'_, Inside>, at: i32, n: i32| -> wasmtime::Result<()> {
            let x = read(&mut c, at, n)?;
            c.data_mut().sent = x;
            Ok(())
        }),
        "take" => Func::wrap(store, |mut c: Caller<'_, Inside>, at: i32| -> wasmtime::Result<()> {
            let m = memory(&mut c)?;
            let x = std::mem::take(&mut c.data_mut().answer);
            m.write(&mut c, at as u32 as usize, &x).map_err(|_| wasmtime::Error::msg("it names a place outside its memory"))
        }),
        _ => Func::wrap(store, |mut c: Caller<'_, Inside>, at: i32, n: i32| -> wasmtime::Result<i32> {
            let q = read(&mut c, at, n)?;
            let sent = std::mem::take(&mut c.data_mut().sent);
            // Nobody can be asked while it only says what it is.
            let Some(mut host) = c.data_mut().host.take() else { return Err(wasmtime::Error::msg("it asks for something before it is opened")) };
            let done = serde_json::from_slice(&q).map_err(|e| Error(format!("That is no question in JSON: {e}"))).and_then(|q| host(q, sent));
            c.data_mut().host = Some(host);
            let done = done.and_then(|x| if x.len() > MOST { fail("The answer is too long") } else { Ok(x) });
            let (sign, x) = match done { Ok(x) => (1, x), Err(e) => (-1, e.0.into_bytes()) };
            let n = x.len() as i32;
            c.data_mut().answer = x;
            Ok(if sign > 0 { n } else { -1 - n })
        }),
    }.into()
}

impl Desk {
    pub fn new(code: &[u8], host: Host) -> Result<Self> {
        let limits = crate::extension::limits();
        let mut o = Open::new(code, Inside { limits, host: Some(host), sent: vec![], answer: vec![] }, |x| &mut x.limits, import)?;
        let (room, event) = (o.function("room")?, o.function("event")?);
        Ok(Self { memory: o.memory, room, event, store: o.store })
    }

    /// Tells it that something has happened, and waits until it is done with it.
    pub fn tell(&mut self, event: &Value) -> Result<()> {
        let text = serde_json::to_vec(event).map_err(|e| Error(e.to_string()))?;
        if text.len() > MOST { return fail("That is too much at once") }
        let wrong = |e: wasmtime::Error| bad("stopped with a fault", format!("{e:#}").lines().next().unwrap_or("").to_owned());
        self.store.set_fuel(EVENT).map_err(wrong)?;
        let at = self.room.call(&mut self.store, text.len() as i32).map_err(wrong)?;
        self.memory.write(&mut self.store, at as u32 as usize, &text).map_err(|_| Error("The extension gives a place outside its memory for `room`".into()))?;
        self.event.call(&mut self.store, text.len() as i32).map_err(wrong)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Asks `{"do":"time"}` at every event, and then sends what it got back as `{"do":"show"}`.
    const ECHO: &str = r#"(module
        (import "kanade" "ask" (func $ask (param i32 i32) (result i32)))
        (import "kanade" "send" (func $send (param i32 i32)))
        (import "kanade" "take" (func $take (param i32)))
        (memory (export "memory") 1)
        (data (i32.const 0) "{\"name\":\"echo\",\"about\":\"Says it back\",\"panel\":true}\00")
        (data (i32.const 100) "{\"do\":\"time\"}{\"do\":\"show\"}")
        (func (export "about") (result i32) i32.const 0)
        (func (export "room") (param i32) (result i32) i32.const 2000)
        (func (export "event") (param i32) (local $n i32)
            (local.set $n (call $ask (i32.const 100) (i32.const 13)))
            (if (i32.lt_s (local.get $n) (i32.const 0)) (then (local.set $n (i32.sub (i32.const -1) (local.get $n)))))
            (call $take (i32.const 1000))
            (call $send (i32.const 1000) (local.get $n))
            (drop (call $ask (i32.const 113) (i32.const 13)))))"#;

    #[test]
    fn it_asks_and_gets_answers() {
        let heard: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let h = heard.clone();
        let mut d = Desk::new(ECHO.as_bytes(), Box::new(move |q, sent| {
            h.lock().unwrap().push((q["do"].as_str().unwrap().into(), String::from_utf8(sent).unwrap()));
            if q["do"] == "time" && h.lock().unwrap().len() > 2 { return fail("not now") }
            Ok(b"noon".to_vec())
        })).unwrap();
        d.tell(&serde_json::json!({"event": "open"})).unwrap();
        d.tell(&serde_json::json!({"event": "press"})).unwrap();
        let l = heard.lock().unwrap().clone();
        let l: Vec<(&str, &str)> = l.iter().map(|x| (x.0.as_str(), x.1.as_str())).collect();
        assert_eq!(l, [("time", ""), ("show", "noon"), ("time", ""), ("show", "not now")]);
    }

    #[test]
    fn it_is_closed_in() {
        let a = crate::extension::about(ECHO.as_bytes()).unwrap();
        assert!(a.panel && !a.sound);
        // Asking for anything else from outside is refused, and so is asking while it only describes itself.
        let e = crate::extension::about(ECHO.replace("\"take\" (func", "\"files\" (func").as_bytes()).unwrap_err().0;
        assert!(e.contains("kanade.files"), "{e}");
        let early = ECHO.replace("(func (export \"about\") (result i32) i32.const 0)", "(func (export \"about\") (result i32) (drop (call $ask (i32.const 100) (i32.const 13))) i32.const 0)");
        assert!(crate::extension::about(early.as_bytes()).is_err());
        // One that never ends is stopped, and one that points outside its memory too.
        let endless = ECHO.replace("(drop (call $ask (i32.const 113) (i32.const 13)))", "(loop $l (br $l))");
        assert!(Desk::new(endless.as_bytes(), Box::new(|_, _| Ok(vec![]))).unwrap().tell(&Value::Null).is_err());
        let outside = ECHO.replace("(call $ask (i32.const 100)", "(call $ask (i32.const 9999999)");
        assert!(Desk::new(outside.as_bytes(), Box::new(|_, _| Ok(vec![]))).unwrap().tell(&Value::Null).is_err());
    }
}
