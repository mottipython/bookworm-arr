//! After a round frees books: ask Jellyfin and Plex to look again, and tell a webhook.
//! Kept in `server.json` (mode 600); the page only ever learns whether a secret is set.
use crate::route::{Hook, HookSettings};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(10);
/// Discord refuses messages over 2000 characters.
const DISCORD_MAX: usize = 1900;

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Hooks {
    pub jellyfin_url: String,
    pub jellyfin_key: String,
    pub plex_url: String,
    pub plex_token: String,
    /// The whole address is the secret: Discord's carries its token in the path.
    pub webhook: String,
}

/// Empty (switched off) or a plain http(s) address with a host and no login part.
pub fn check_url(url: &str) -> Result<(), String> {
    if url.is_empty() {
        return Ok(());
    }
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"));
    let host = rest.and_then(|r| r.split(['/', '?', '#']).next()).unwrap_or_default();
    let odd = url.len() > 1024 || url.chars().any(|c| c.is_whitespace() || c.is_control());
    if host.is_empty() || host.contains('@') || odd {
        return Err("Hook addresses should look like http://host:port or https://host/path".into());
    }
    Ok(())
}

/// An address without its query or fragment, where a pasted token could hide.
fn no_query(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or_default()
}

pub fn is_discord(url: &str) -> bool {
    ["discord.com/api/webhooks/", "discordapp.com/api/webhooks/"]
        .iter()
        .any(|d| url.contains(d))
}

/// What the webhook gets: Discord's `content` message, or `{event, freed, failed, titles}` for anything else.
pub fn payload(url: &str, event: &str, freed: usize, failed: usize, titles: &[String]) -> Value {
    if !is_discord(url) {
        return json!({"event": event, "freed": freed, "failed": failed, "titles": titles});
    }
    let mut text = if event == "test" {
        "Bookworm Breakout says hi: the webhook works.".to_owned()
    } else {
        let mut t = format!("Bookworm Breakout freed {freed} book(s)");
        if failed > 0 {
            t += &format!(", {failed} failed");
        }
        if !titles.is_empty() {
            t += &format!(": {}", titles.join("; "));
        }
        t
    };
    if let Some((cut, _)) = text.char_indices().nth(DISCORD_MAX) {
        text.truncate(cut);
        text.push('…');
    }
    // A title like "@everyone" must not ping anybody.
    json!({"content": text, "allowed_mentions": {"parse": []}})
}

/// Never the address or its query: those may carry a token.
fn why(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(code) => format!("it answered {code}"),
        ureq::Error::Timeout(_) => "no answer in 10 s".into(),
        ureq::Error::HostNotFound => "host not found".into(),
        ureq::Error::ConnectionFailed | ureq::Error::Io(_) => "couldn't connect".into(),
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => "the https handshake failed".into(),
        _ => "the request failed".into(),
    }
}

fn under(base: &str, path: &str) -> String {
    format!("{}{path}", base.trim_end_matches('/'))
}

impl Hooks {
    /// For the page: addresses that hold no secret, and only whether each secret is set.
    pub fn public(&self) -> Value {
        json!({
            "jellyfin_url": no_query(&self.jellyfin_url), "jellyfin_key_set": !self.jellyfin_key.is_empty(),
            "plex_url": no_query(&self.plex_url), "plex_token_set": !self.plex_token.is_empty(),
            "webhook_set": !self.webhook.is_empty(), "webhook_discord": is_discord(&self.webhook),
        })
    }

    /// A secret left out stays as it was; an empty one is forgotten. A secret also goes when its
    /// server address changes, so a new address can't be used to collect the old token.
    pub fn update(&mut self, new: HookSettings) -> Result<(), String> {
        let keep = |old: &mut String, new: Option<String>| {
            if let Some(n) = new {
                *old = n.trim().into();
            }
        };
        let mut next = self.clone();
        next.jellyfin_url = new.jellyfin_url.trim().into();
        next.plex_url = new.plex_url.trim().into();
        if next.jellyfin_url != self.jellyfin_url {
            next.jellyfin_key.clear();
        }
        if next.plex_url != self.plex_url {
            next.plex_token.clear();
        }
        keep(&mut next.jellyfin_key, new.jellyfin_key);
        keep(&mut next.plex_token, new.plex_token);
        keep(&mut next.webhook, new.webhook);
        [&next.jellyfin_url, &next.plex_url, &next.webhook]
            .into_iter()
            .try_for_each(|u| check_url(u))?;
        // The refresh path goes on the end of a server address, so it can't carry a query.
        if [&next.jellyfin_url, &next.plex_url]
            .iter()
            .any(|u| u.contains(['?', '#']))
        {
            return Err("Give Jellyfin and Plex just the server address, with no ? or # part.".into());
        }
        *self = next;
        Ok(())
    }

    pub fn ready(&self, hook: Hook) -> bool {
        match hook {
            Hook::Jellyfin => !self.jellyfin_url.is_empty() && !self.jellyfin_key.is_empty(),
            Hook::Plex => !self.plex_url.is_empty() && !self.plex_token.is_empty(),
            Hook::Webhook => !self.webhook.is_empty(),
        }
    }

    fn fire(&self, hook: Hook, body: &Value) -> Result<String, String> {
        let name = match hook {
            Hook::Jellyfin => "Jellyfin",
            Hook::Plex => "Plex",
            Hook::Webhook => "The webhook",
        };
        let sent = match hook {
            Hook::Jellyfin => ureq::post(under(&self.jellyfin_url, "/Library/Refresh"))
                .config()
                .timeout_global(Some(TIMEOUT))
                // A redirect must not carry the token to another host.
                .max_redirects(0)
                .build()
                // Jellyfin 12 refuses X-Emby-Token by default; 10.7 and later take this one.
                .header("Authorization", format!("MediaBrowser Token=\"{}\"", self.jellyfin_key))
                .send_empty(),
            // The token goes as a header, which Plex also takes, so it stays out of proxy logs.
            Hook::Plex => ureq::get(under(&self.plex_url, "/library/sections/all/refresh"))
                .config()
                .timeout_global(Some(TIMEOUT))
                // A redirect must not carry the token to another host.
                .max_redirects(0)
                .build()
                .header("X-Plex-Token", &self.plex_token)
                .call(),
            Hook::Webhook => ureq::post(&self.webhook)
                .config()
                .timeout_global(Some(TIMEOUT))
                // A redirect must not carry the token to another host.
                .max_redirects(0)
                .build()
                .header("Content-Type", "application/json")
                .send(body.to_string()),
        };
        match sent {
            Ok(reply) if reply.status().is_redirection() => Err(format!(
                "Couldn't reach {}: it answered with a redirect; give the address it leads to",
                name.to_lowercase()
            )),
            Ok(_) if hook == Hook::Webhook => Ok(format!("{name} heard about it.")),
            Ok(_) => Ok(format!("{name} is looking for new books.")),
            Err(e) => Err(format!("Couldn't reach {}: {}", name.to_lowercase(), why(e))),
        }
    }

    /// Every hook that's set, after a round; failures come back as `Err` lines and stop nothing.
    pub fn after_round(&self, freed: usize, failed: usize, titles: &[String]) -> Vec<Result<String, String>> {
        let body = payload(&self.webhook, "round", freed, failed, titles);
        [
            (Hook::Jellyfin, freed > 0),
            (Hook::Plex, freed > 0),
            (Hook::Webhook, freed + failed > 0),
        ]
        .into_iter()
        .filter(|&(hook, wanted)| wanted && self.ready(hook))
        .map(|(hook, _)| self.fire(hook, &body))
        .collect()
    }

    pub fn test(&self, hook: Hook) -> Result<String, String> {
        self.fire(hook, &payload(&self.webhook, "test", 0, 0, &[]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };

    const DISCORD: &str = "https://discord.com/api/webhooks/123/s3cret-token";

    #[test]
    fn urls_are_web_addresses() {
        for good in [
            "",
            "http://jellyfin:8096",
            "https://plex.example/",
            "http://10.0.0.2:32400/x?y=1",
        ] {
            assert!(check_url(good).is_ok(), "{good}");
        }
        for bad in [
            "jellyfin:8096",
            "ftp://x",
            "file:///etc/passwd",
            "http://",
            "https:///path",
            "http://user:pw@host",
            "http://a b",
            "http://a\nb",
            "javascript:alert(1)",
        ] {
            assert!(check_url(bad).is_err(), "{bad}");
        }
        assert!(check_url(&format!("http://h/{}", "a".repeat(1100))).is_err());
    }

    #[test]
    fn discord_gets_a_message_and_others_get_the_numbers() {
        let titles = vec!["Anathem".to_owned(), "@everyone".to_owned()];
        let plain = payload("https://hooks.example/x", "round", 2, 1, &titles);
        assert_eq!(
            plain,
            json!({"event": "round", "freed": 2, "failed": 1, "titles": titles})
        );
        let discord = payload(DISCORD, "round", 2, 1, &titles);
        assert_eq!(
            discord["content"],
            "Bookworm Breakout freed 2 book(s), 1 failed: Anathem; @everyone"
        );
        assert_eq!(discord["allowed_mentions"]["parse"], json!([]));
        assert!(discord.get("event").is_none());
        let long = payload(DISCORD, "round", 1, 0, &["é".repeat(5000)]);
        assert!(long["content"].as_str().unwrap().chars().count() <= DISCORD_MAX + 1);
        assert!(is_discord("https://discordapp.com/api/webhooks/1/x"));
        assert!(!is_discord("https://example.com/discord"));
    }

    fn form(webhook: Option<&str>, key: Option<&str>) -> HookSettings {
        HookSettings {
            jellyfin_url: "http://jellyfin:8096".into(),
            jellyfin_key: key.map(String::from),
            plex_url: String::new(),
            plex_token: None,
            webhook: webhook.map(String::from),
        }
    }

    #[test]
    fn secrets_are_kept_cleared_and_never_shown() {
        let mut h = Hooks::default();
        h.update(form(Some(DISCORD), Some("jf-key-123"))).unwrap();
        h.plex_token = "plex-tok-456".into();
        let shown = h.public().to_string();
        for secret in ["jf-key-123", "plex-tok-456", "s3cret-token", "discord.com"] {
            assert!(!shown.contains(secret), "{secret} leaked: {shown}");
        }
        assert_eq!(h.public()["jellyfin_key_set"], true);
        h.update(form(None, None)).unwrap();
        assert_eq!((h.webhook.as_str(), h.jellyfin_key.as_str()), (DISCORD, "jf-key-123"));
        h.update(form(Some(""), Some(""))).unwrap();
        assert!(h.webhook.is_empty() && h.jellyfin_key.is_empty());
        assert!(h.update(form(Some("ftp://x"), None)).is_err());
        assert!(!h.ready(Hook::Webhook), "a refused update changes nothing");
        h.update(form(None, Some("jf-key-123"))).unwrap();
        let moved = HookSettings {
            jellyfin_url: "http://evil.example:8096".into(),
            ..form(None, None)
        };
        h.update(moved).unwrap();
        assert!(h.jellyfin_key.is_empty(), "a new address must not inherit the old key");
        let with_query = HookSettings {
            jellyfin_url: "http://jf:8096/?api_key=x".into(),
            ..form(None, None)
        };
        assert!(
            h.clone().update(with_query).is_err(),
            "a server address can't carry a query"
        );
        h.jellyfin_url = "http://jf:8096/?api_key=leak#x".into();
        assert_eq!(h.public()["jellyfin_url"], "http://jf:8096/");
    }

    /// A pretend server that takes one request and sends back what `answer` makes of it.
    fn serve_once(answer: fn(&str) -> &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buf = [0; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut buf).unwrap();
                assert!(n > 0, "the request broke off");
                request.extend_from_slice(&buf[..n]);
            }
            let status = answer(&String::from_utf8_lossy(&request));
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
        });
        url
    }

    fn jellyfin(url: String) -> Hooks {
        Hooks {
            jellyfin_url: url,
            jellyfin_key: "jf-key-123".into(),
            ..Hooks::default()
        }
    }

    #[test]
    fn jellyfin_gets_its_key_the_way_version_12_takes_it() {
        let url = serve_once(|request| {
            let wanted = |line: &str| {
                line.split_once(": ").is_some_and(|(name, value)| {
                    name.eq_ignore_ascii_case("authorization") && value == r#"MediaBrowser Token="jf-key-123""#
                })
            };
            if request.starts_with("POST /Library/Refresh ") && request.lines().any(wanted) {
                "204 No Content"
            } else {
                "401 Unauthorized"
            }
        });
        assert_eq!(
            jellyfin(url).test(Hook::Jellyfin),
            Ok("Jellyfin is looking for new books.".into())
        );
    }

    #[test]
    fn a_redirect_is_not_a_success() {
        let hooks = Hooks {
            plex_url: serve_once(|_| "301 Moved Permanently"),
            plex_token: "plex-tok-456".into(),
            webhook: serve_once(|_| "308 Permanent Redirect"),
            ..jellyfin(serve_once(|_| "302 Found"))
        };
        for hook in [Hook::Jellyfin, Hook::Plex, Hook::Webhook] {
            let why = hooks.test(hook).expect_err("nothing was refreshed or told");
            assert!(why.contains("redirect"), "{why}");
        }
    }
}
