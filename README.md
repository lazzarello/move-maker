# Move Maker

Fetches one production E-Trade AVGO equity quote and prints the existing sale/tax estimate: half of 570 shares, with 15% tax and integer-cent rounding. No orders are placed.

## Run

With Nix and devenv installed:

```sh
devenv shell -- cargo run --locked
```

On first use, enter your **production** E-Trade API key and secret at the hidden prompts. Alternatively, set both `ETRADE_API_KEY` and `ETRADE_API_SECRET` in your environment before running; these are used only when no saved credentials exist. Partial, empty or invalid environment credentials fail safely. Avoid putting secrets in shell history, project files or logs.

Open the displayed official E-Trade authorization URL in your browser, sign in, approve access, then paste the verifier code at the hidden prompt. This is E-Trade's OAuth 1.0 out-of-band verifier flow, not OAuth2 device-code polling. Do not share or record the authorization URL or terminal session.

### Saved sessions

Credentials and OAuth tokens are saved in your OS keychain using the crate's keychain support. On Linux, an unlocked login collection and a running desktop Secret Service (for example GNOME Keyring or KeePassXC with Secret Service enabled) are required. Missing or locked secure storage fails explicitly; there is no plaintext fallback.

Credential priority is **saved keychain credentials → environment variables → interactive prompts**. Saved credentials remain until you remove them, so even after token expiry you do not need to enter the API key/secret again. To change accounts/credentials or reset a corrupt session, remove the keychain item with namespace/service `move-maker` and key/account `production-etrade-session` in your OS credential manager (Linux label: `secret for etradectl production-etrade-session@move-maker`).

[E-Trade access tokens expire at midnight US Eastern](https://apisb.etrade.com/docs/api/authorization/get_access_token.html) on their authorization date, not after 24 hours. The saved deadline accounts for daylight-saving time and is not extended by later requests. Tokens also become inactive after **two idle hours**. This application reauthorizes through the browser after inactivity, expiry or a backward clock change rather than using automatic token renewal. Stale tokens are discarded when the application next starts; saved API credentials are retained.

Repeated runs within those limits reuse the token without any prompts and can run without a terminal. A successful quote request updates the saved last-use time. First authorization and reauthorization still require an interactive terminal and browser approval.

The account must have the appropriate realtime market-data agreement/entitlement. The ALL quote request does not itself grant realtime access. Only `REALTIME` AVGO equity responses are used; delayed, closing, extended-hours, missing or unsupported status, quote messages/errors and invalid prices fail without a sale estimate. The price is `All.lastTrade`, rounded to cents; the displayed UTC timestamp is the API's quote timestamp, not necessarily the time of the last trade. Outside trading hours, even realtime last-trade data may be old; no arbitrary freshness cutoff is applied.

## Offline checks

```sh
devenv shell -- cargo fmt --check
devenv shell -- cargo check --locked
devenv shell -- cargo test --locked
devenv shell -- cargo clippy --locked --all-targets -- -D warnings
```

`devenv.nix` supplies Rust, pkg-config and OpenSSL; the crate builds its bundled libsodium dependency. No plaintext credential files or logging backend are configured. E-Trade errors are deliberately replaced with safe messages. The crate has internal transport unwraps; unexpected panics terminate nonzero with a generic message rather than exposing upstream details.

The user has verified live authentication and AVGO quotes. The new persistent-session/environment behavior still needs a live check: authorize once, run again within two hours and before Eastern midnight, and confirm that no credential or browser prompts appear. For the environment path, start without a saved Move Maker keychain entry and supply both variables. Offline tests use an in-memory store and synthetic credentials; they do not access your keychain or make authenticated calls.
