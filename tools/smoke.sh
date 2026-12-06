#!/bin/bash
# Smoke test for a fresh bookworm-arr (no password set yet, throwaway config). Prints no secrets.
# Usage: tools/smoke.sh [http://127.0.0.1:8484]
B=${1:-http://127.0.0.1:8484}
J=$(mktemp)
pass=0; fail=0
check() { if [ "$2" = "$3" ]; then echo "PASS $1 ($2)"; pass=$((pass+1)); else echo "FAIL $1: got $2 want $3"; fail=$((fail+1)); fi; }
code() { curl -s -o /dev/null -w '%{http_code}' "$@"; }
check "health" "$(code $B/api/health)" 200
check "state says needs password" "$(curl -s $B/api/state | grep -o '"needs_password":true')" '"needs_password":true'
check "books refused without login" "$(code $B/api/books)" 401
check "settings refused without login" "$(code $B/api/settings)" 401
check "setup without CSRF header" "$(code -X POST -d '{"password":"averylongpassword"}' $B/api/setup)" 403
check "setup with short password" "$(code -X POST -H 'X-Bookworm: 1' -d '{"password":"short"}' $B/api/setup)" 400
HF=$(mktemp)
check "setup" "$(code -D $HF -c $J -X POST -H 'X-Bookworm: 1' -d '{"password":"averylongpassword"}' $B/api/setup)" 200
check "setup twice refused" "$(code -X POST -H 'X-Bookworm: 1' -d '{"password":"anotherlongpassword"}' $B/api/setup)" 409
check "cookie flags" "$(grep -ci 'Set-Cookie: bookworm_session=[0-9a-f]\{64\}; Path=/; HttpOnly; SameSite=Strict; Max-Age=604800' $HF)" 1
check "books with session" "$(code -b $J $B/api/books)" 200
check "POST with session but no CSRF header" "$(code -b $J -X POST $B/api/cancel)" 403
check "POST with session and CSRF header" "$(code -b $J -X POST -H 'X-Bookworm: 1' $B/api/cancel)" 200
check "GET on a POST route" "$(code -b $J $B/api/cancel)" 404
check "PUT refused" "$(code -b $J -X PUT $B/api/cancel)" 405
check "bad ASIN" "$(code -b $J -X POST -H 'X-Bookworm: 1' -d '{"asins":["../etc/passwd"]}' $B/api/grab)" 400
check "unknown field" "$(code -b $J -X POST -H 'X-Bookworm: 1' -d '{"asins":["B00IIS32NI"],"x":1}' $B/api/grab)" 400
check "settings outside volume" "$(code -b $J -X POST -H 'X-Bookworm: 1' -d '{"source":"/etc","output":"/etc","mp3":false,"split":false,"template":"","small_downloads":false,"watch":false,"hours":6,"abs_url":"","abs_library":"","ntfy":""}' $B/api/settings)" 400
check "glue path escape" "$(code -b $J -X POST -H 'X-Bookworm: 1' -d '{"files":["../a.m4b","b.m4b"],"name":"c.m4b"}' $B/api/glue)" 400
check "listen refused without login" "$(code $B/api/listen)" 401
check "listen with session" "$(code -b $J $B/api/listen)" 200
check "audio path escape" "$(code -b $J "$B/api/audio?f=..%2F..%2Fetc%2Fpasswd")" 404
check "PUT position without CSRF header" "$(code -b $J -X PUT -d '{"book":"a.m4b","file":0,"seconds":1}' $B/api/position)" 403
check "PUT position" "$(code -b $J -X PUT -H 'X-Bookworm: 1' -d '{"book":"a.m4b","file":0,"seconds":1}' $B/api/position)" 200
check "Audible spot refused without login" "$(code "$B/api/audible/position?asin=B00IIS32NI")" 401
check "Audible spot bad ASIN" "$(code -b $J "$B/api/audible/position?asin=..%2Fx")" 400
check "Audible spot push without CSRF header" "$(code -b $J -X PUT -d '{"asin":"B00IIS32NI","seconds":1}' $B/api/audible/position)" 403
check "Audible spot, nobody signed in" "$(code -b $J "$B/api/audible/position?asin=B00IIS32NI")" 409
check "version with session" "$(code -b $J $B/api/version)" 200
check "hooks refused without login" "$(code $B/api/hooks)" 401
check "hooks save without CSRF header" "$(code -b $J -X POST -d '{"jellyfin_url":"","plex_url":""}' $B/api/hooks)" 403
check "hooks refuse a file address" "$(code -b $J -X POST -H 'X-Bookworm: 1' -d '{"jellyfin_url":"file:///etc/passwd","plex_url":""}' $B/api/hooks)" 400
check "hooks secret not echoed" "$(curl -s -b $J -X POST -H 'X-Bookworm: 1' -d '{"jellyfin_url":"http://127.0.0.1:9","jellyfin_key":"smoke-secret","plex_url":""}' $B/api/hooks | grep -c smoke-secret)" 0
check "hook test, unset" "$(code -b $J -X POST -H 'X-Bookworm: 1' -d '{"hook":"plex"}' $B/api/hooks/test)" 400
check "sign-out, nobody signed in" "$(code -b $J -X POST -H 'X-Bookworm: 1' $B/api/accounts/sign-out)" 409
check "oversized body" "$(head -c 70000 /dev/zero | tr '\0' a | code -b $J -X POST -H 'X-Bookworm: 1' --data-binary @- $B/api/login)" 413
check "apikey readable by session" "$(code -b $J $B/api/apikey)" 200
KEY=$(curl -s -b $J $B/api/apikey | sed 's/.*"key":"\([0-9a-f]*\)".*/\1/')
check "API key works for GET" "$(code -H "X-Api-Key: $KEY" $B/api/books)" 200
check "API key POST needs CSRF header" "$(code -H "X-Api-Key: $KEY" -X POST $B/api/cancel)" 403
check "API key POST with header" "$(code -H "X-Api-Key: $KEY" -H 'X-Bookworm: 1' -X POST $B/api/cancel)" 200
check "API key cannot read the key" "$(code -H "X-Api-Key: $KEY" $B/api/apikey)" 403
check "API key cannot sign out" "$(code -H "X-Api-Key: $KEY" -H 'X-Bookworm: 1' -X POST $B/api/accounts/sign-out)" 403
check "wrong API key" "$(code -H 'X-Api-Key: nope' $B/api/books)" 401
check "logout" "$(code -b $J -X POST -H 'X-Bookworm: 1' $B/api/logout)" 200
check "session gone after logout" "$(code -b $J $B/api/books)" 401
for i in 1 2 3 4 5; do code -X POST -H 'X-Bookworm: 1' -d '{"password":"wrongwrongwrong"}' $B/api/login >/dev/null; done
check "rate limit after 5 wrong passwords" "$(code -X POST -H 'X-Bookworm: 1' -d '{"password":"averylongpassword"}' $B/api/login)" 429
check "static page" "$(code $B/)" 200
check "static js" "$(code $B/app.js)" 200
check "art" "$(code $B/art/busy-sprite.webp)" 200
check "404" "$(code $B/nope)" 404
H=$(curl -s -D - -o /dev/null $B/)
for h in "Content-Security-Policy: default-src 'self'" "X-Content-Type-Options: nosniff" "Referrer-Policy: no-referrer" "frame-ancestors 'none'" "X-Frame-Options: DENY"; do
  check "header $h" "$(echo "$H" | grep -ci "$h")" 1
done
rm -f $J $HF
echo "passed $pass, failed $fail"
