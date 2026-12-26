//! Fetches things for extensions, only over https and only from sites that were allowed, also when a site sends one on.

use std::io::Read;
use std::time::Duration;

use kanade_core::{Error, Result, fail};

use crate::jobs;

pub struct Asked<'a> {
    pub url: &'a str,
    /// GET, or POST with a body.
    pub body: Option<&'a [u8]>,
    pub headers: &'a [(String, String)],
    /// The most bytes that are taken.
    pub limit: u64,
}

/// The site of an address, in small letters. Only for safe addresses with a plain name.
pub fn site(url: &str) -> Result<String> {
    let no = || Error(format!("{} is no address that can be fetched. It must begin with https:// and name a site", url.chars().take(200).collect::<String>()));
    let u: ureq::http::Uri = url.parse().map_err(|_| no())?;
    let host = u.host().ok_or_else(no)?.to_ascii_lowercase();
    if u.scheme_str() != Some("https") || u.port_u16().is_some_and(|p| p != 443) || u.authority().is_some_and(|a| a.as_str().contains('@')) || !kanade_core::extension::good_site(&host) { return Err(no()) }
    Ok(host)
}

/// The answer, piece by piece. `may` says whether a site is allowed; `take` gets each piece and how much of the whole is there, if known.
pub fn fetch(a: &Asked, may: &dyn Fn(&str) -> bool, take: &mut dyn FnMut(&[u8], Option<f32>) -> Result<()>) -> Result<()> {
    // Tests must not reach out by accident.
    if std::env::var_os("KANADE_OFFLINE").is_some() { return fail("Kanade is offline") }
    let agent = ureq::Agent::new_with_config(ureq::Agent::config_builder().https_only(true).max_redirects(0).http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(20))).timeout_recv_response(Some(Duration::from_secs(40))).user_agent("Kanade").build());
    let (mut url, first) = (a.url.to_owned(), site(a.url)?);
    for _ in 0..6 {
        let at = site(&url)?;
        if !may(&at) { return fail(format!("It may not reach {at}")) }
        let wrong = |e: &dyn std::fmt::Display| Error(format!("{at} cannot be reached: {e}"));
        // What is meant for one site is not shown to another.
        let headers = a.headers.iter().filter(|_| at == first);
        let mut r = match a.body {
            Some(b) if at == first => headers.fold(agent.post(&url), |r, (k, v)| r.header(k, v)).send(b),
            _ => headers.fold(agent.get(&url), |r, (k, v)| r.header(k, v)).call(),
        }.map_err(|e| wrong(&e))?;
        let status = r.status().as_u16();
        if (300..400).contains(&status) && let Some(to) = r.headers().get("location").and_then(|l| l.to_str().ok()) {
            url = if to.starts_with('/') { format!("https://{at}{to}") } else { to.to_owned() };
            continue;
        }
        let whole = r.body().content_length();
        if whole.is_some_and(|n| n > a.limit) { return fail(format!("That is too large: {:.0} MB", whole.unwrap_or(0) as f64 / 1e6)) }
        let mut body = r.body_mut().with_config().limit(a.limit).reader();
        if !(200..300).contains(&status) {
            let mut t = vec![0; 300];
            let n = body.read(&mut t).unwrap_or(0);
            return fail(format!("{at} answers {status}: {}", String::from_utf8_lossy(&t[..n]).split_whitespace().collect::<Vec<_>>().join(" ")));
        }
        let (mut part, mut size) = (vec![0u8; 1 << 16], 0u64);
        loop {
            let n = body.read(&mut part).map_err(|e| wrong(&e))?;
            if n == 0 { return Ok(()) }
            size += n as u64;
            take(&part[..n], whole.map(|w| (size as f32 / w.max(1) as f32).min(1.0)))?;
            if !jobs::go_on() { return fail("Stopped") }
        }
    }
    fail(format!("{first} sends one from place to place without end"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_safe_addresses() {
        assert_eq!(site("https://Freesound.org/apiv2/?q=a").unwrap(), "freesound.org");
        for bad in ["http://freesound.org", "https://127.0.0.1/a", "https://[::1]/", "https://localhost/a", "https://user@freesound.org/", "https://freesound.org:8080/", "file:///c:/a", "ftp://a.org", ""] { assert!(site(bad).is_err(), "{bad}") }
        let e = fetch(&Asked { url: "https://example.org/", body: None, headers: &[], limit: 10 }, &|_| false, &mut |_, _| Ok(())).unwrap_err().0;
        assert_eq!(e, "It may not reach example.org");
    }
}
