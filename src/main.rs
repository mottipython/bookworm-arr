//! `bookworm-arr`: serves the web app on `BOOKWORM_BIND` with a handful of worker threads.
use bookworm_arr::{
    api::{App, Caller},
    auth, config, route, watch,
    web::{Resp, SECURITY_HEADERS},
};
use std::{
    io::{Cursor, Read},
    net::{IpAddr, SocketAddr},
    process::ExitCode,
    sync::Arc,
    thread,
};
use tiny_http::{Header, Request, Response, Server};

const WORKERS: usize = 8;

fn header(rq: &Request, name: &str) -> Option<String> {
    rq.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str().to_owned())
}

/// Every `X-Forwarded-For` line joined in order, so a client's own line cannot hide the proxy's.
fn forwarded_for(rq: &Request) -> Option<String> {
    let lines: Vec<&str> = rq
        .headers()
        .iter()
        .filter(|h| h.field.equiv("X-Forwarded-For"))
        .map(|h| h.value.as_str())
        .collect();
    (!lines.is_empty()).then(|| lines.join(","))
}

fn answer(app: &Arc<App>, rq: &mut Request) -> Resp {
    let method = rq.method().as_str().to_owned();
    let url = rq.url().to_owned();
    let limit = route::max_body(&app.env.base, &url);
    if rq.body_length().is_some_and(|n| n > limit) {
        return Resp::error(413, "That's more than a bookworm can chew");
    }
    let mut body = Vec::new();
    if rq.as_reader().take(limit as u64 + 1).read_to_end(&mut body).is_err() {
        return Resp::error(400, "The request broke off");
    }
    let who = Caller {
        ip: app.env.trusted_proxies.client(
            rq.remote_addr().map_or(IpAddr::from([0, 0, 0, 0]), |a| a.ip()),
            forwarded_for(rq).as_deref(),
        ),
        token: header(rq, "Cookie").and_then(|c| route::cookie(&c).map(String::from)),
        api_key: header(rq, "X-Api-Key"),
        csrf: header(rq, auth::CSRF_HEADER),
        writes: method != "GET",
        range: header(rq, "Range"),
    };
    match route::parse(&app.env.base, &method, &url, &body) {
        Ok(route) => app.handle(route, &who),
        Err((status, why)) => Resp::error(status, why),
    }
}

fn serve(app: &Arc<App>, mut rq: Request) {
    let resp = answer(app, &mut rq);
    let api = rq.url().contains("/api/");
    let cache = if api { "no-store" } else { "no-cache" };
    let (reader, len): (Box<dyn Read + Send>, u64) = match resp.stream {
        Some(stream) => stream,
        None => {
            let len = resp.body.len() as u64;
            (Box::new(Cursor::new(resp.body)), len)
        }
    };
    let mut out = Response::new(resp.status.into(), Vec::new(), reader, usize::try_from(len).ok(), None);
    let own: Vec<&str> = resp.headers.iter().map(|(name, _)| *name).collect();
    let headers: Vec<(&str, String)> = [("Content-Type", resp.mime), ("Cache-Control", cache)]
        .into_iter()
        .chain(SECURITY_HEADERS)
        .filter(|(k, _)| !own.contains(k))
        .map(|(k, v)| (k, v.to_owned()))
        .chain(resp.headers)
        .collect();
    for (name, value) in headers {
        if let Ok(h) = Header::from_bytes(name.as_bytes(), value.as_bytes()) {
            out.add_header(h);
        }
    }
    let _ = rq.respond(out);
}

/// Where the server listening on `bind` answers: `bind` itself, or this machine if it takes every address.
fn reachable(bind: &str) -> String {
    match bind.parse::<SocketAddr>() {
        Ok(a) if a.ip().is_unspecified() => format!("127.0.0.1:{}", a.port()),
        _ => bind.to_owned(),
    }
}

/// `--health`: the image's HEALTHCHECK, so the image needs no curl.
fn health(env: &config::Env) -> ExitCode {
    let url = format!("http://{}{}/api/health", reachable(&env.bind), env.base);
    match ureq::get(&url)
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(4)))
        .build()
        .call()
    {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// `--reset-password`: for `docker exec`, then a restart. The new password is printed once.
fn reset_password() -> ExitCode {
    match config::reset_password() {
        Ok(password) => {
            println!("New password: {password}");
            println!("Restart the container to use it (docker restart bookworm), log in, then pick your own");
            println!("under Gear up, Keys to the cage. Everyone logged in is logged out by the restart.");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Couldn't reset the password: {e}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    if std::env::args().any(|a| a == "--reset-password") {
        return reset_password();
    }
    let env = match config::Env::from_env() {
        Ok(env) => env,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    if std::env::args().any(|a| a == "--health") {
        return health(&env);
    }
    let server = match Server::http(&env.bind) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            eprintln!("Can't listen on {}: {e}", env.bind);
            return ExitCode::FAILURE;
        }
    };
    println!("The bookworm is listening on http://{}{}/", env.bind, env.base);
    let app = match App::new(env) {
        Ok(app) => Arc::new(app),
        Err(e) => {
            eprintln!("Can't use the config folder: {e}");
            return ExitCode::FAILURE;
        }
    };
    let watcher = Arc::clone(&app);
    thread::spawn(move || watch::run(watcher));
    let workers: Vec<_> = (0..WORKERS)
        .map(|_| {
            let (server, app) = (Arc::clone(&server), Arc::clone(&app));
            thread::spawn(move || {
                while let Ok(rq) = server.recv() {
                    serve(&app, rq);
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_asks_the_address_the_server_listens_on() {
        assert_eq!(reachable("0.0.0.0:8484"), "127.0.0.1:8484");
        assert_eq!(reachable("[::]:8484"), "127.0.0.1:8484");
        assert_eq!(reachable("192.168.1.5:9000"), "192.168.1.5:9000");
        assert_eq!(reachable("[::1]:8484"), "[::1]:8484");
        assert_eq!(reachable("localhost:8484"), "localhost:8484");
    }
}
