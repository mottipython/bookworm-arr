//! Everything a stranger controls before logging in: method, address, cookie, body and X-Forwarded-For.
#![no_main]
use bookworm_arr::{config, listen, proxy::Trusted, route};
use libfuzzer_sys::fuzz_target;
use std::{net::IpAddr, path::Path};

const METHODS: [&str; 4] = ["GET", "POST", "PUT", "HEAD"];

fuzz_target!(|data: &[u8]| {
    let Some((&pick, rest)) = data.split_first() else { return };
    let text = String::from_utf8_lossy(rest);
    let (url, body) = text.split_once('\n').unwrap_or((&text, ""));
    let method = METHODS[usize::from(pick) % METHODS.len()];
    let base = if pick & 0x80 != 0 { "/bookworm" } else { "" };
    if let Ok(r) = route::parse(base, method, url, body.as_bytes()) {
        let _ = r.public();
    }
    let _ = route::cookie(url);
    let _ = route::decode(url);
    let _ = config::base_url(url);
    let _ = config::inside(Path::new("/audiobooks"), url);
    let _ = listen::range(Some(url), body.len() as u64);
    let _ = Trusted::parse(url);
    let proxies = Trusted::parse("10.0.0.0/8, fd00::/8").unwrap();
    let _ = proxies.client(IpAddr::from([10, 0, 0, 1]), Some(body));
});
