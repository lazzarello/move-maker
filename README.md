# move-maker

Mock AVGO samples at startup, +90 and +180 minutes, only in fixed PST
07:00–16:00 (UTC−08:00). Appends/flushed samples go to `prices.log`.
Estimates use half of the configured shares (rounded down), mock $142.48/share
sold basis and 15% tax. Profit subtracts both sold basis and tax; this is not
tax advice.

## Usage

Local-only (no Signal connection, credential check or send; no daemon needed):

```sh
devenv --option enterShell:string "" shell -- cargo run --offline
```

Help exits immediately, even with `--send-signal`; unknown arguments fail:

```sh
devenv --option enterShell:string "" shell -- cargo run --offline -- --help
```

Copy `settings.example.json` to `settings.json` in the project root and set
`shares` to the total number held, as a nonnegative whole number. Without the
file, local-only polling uses 100 mock shares. For local-only use with custom
shares, you can omit both phone fields.

To send over Signal, also set `sender` to your linked account's phone number
and `recipient` to the destination number. Use international format (`+` and
digits, including the country code). `settings.json` is Git-ignored; don't
commit real numbers or holdings. Run from the project root so the app and
daemon read the same file.

**Only when ready to send real messages**, explicitly opt in:

```sh
devenv --option enterShell:string "" shell -- cargo run --offline -- --send-signal
```

For a short local-only run (no messages), use `--debug`:

```sh
devenv --option enterShell:string "" shell -- cargo run --offline -- --debug
```

`--debug` changes the interval to **10 seconds**: startup, +10s and +20s,
then exit. It does not enable sending or bypass the PST window or deadline.
Combine `--debug --send-signal` only when ready to send up to three real messages.

Stdout reports the poll interval, waits, skipped samples, Signal connection and
sender validation, send attempts, acceptance timestamps, and Signal errors.
Send-attempt output includes the recipient and financial message. A successful
RPC is labelled **server accepted**, not delivered or read; confirm receipt
separately in Signal.

This sends to the configured `recipient` using the configured `sender`.
Each eligible, successfully appended/flushed sample gets one send attempt:
`[DEBUG] AVGO profit: $..., sale: $..., tax: $...` (losses use `-$...`).
The prefix marks mock data, regardless of the polling interval. Skipped samples
never send. The local deadline guard remains in effect.

## Daemon and authentication

`signal-cli-jsonrpc-client` 0.1.1 uses newline-framed TCP JSON-RPC at
`127.0.0.1:7583`, **not HTTP**. `devenv.nix` retains HTTP at `127.0.0.1:8080`
and adds the separate TCP listener. Both are loopback-only. The installed
signal-cli 0.14.9 supports simultaneous `--http` and `--tcp`.

After changing daemon listeners or the configured sender, reload the managed configuration by stopping
and starting it (the first command stops **all**
processes managed by this devenv, so coordinate any other work first):

```sh
devenv --option enterShell:string "" processes down
devenv --option enterShell:string "" up -d signal-cli
```

`devenv shell` autostarts signal-cli when `settings.json` contains a valid
`sender` phone number. The empty `enterShell` override above disables that
hook. Local polling and help do not require the settings file.

Opt-in preflight calls the read-only `listDevices` RPC before polling/sleeping.
It fetches the linked-device list upstream and requires a nonempty, valid list.
Unlike `listAccounts`, this works on single-account daemons. Such daemons ignore
the RPC account selector: the daemon uses `-a` with the sender from
`settings.json`; this check cannot independently attest its phone number.

If missing/unlinked or credentials are rejected, manually run `signal-cli link`
and scan its QR/link on the phone under Signal Settings → Linked Devices →
Link New Device, then restart the daemon when ready. The app never links,
registers or unregisters accounts. Connection failures instead explain the TCP
listener/restart requirement; RPC errors retain their original details.

Connection and each RPC wait are bounded to five seconds. RPC errors,
recipient failures and malformed/unexpected responses exit with an error.
Only timestamped results with matching recipient and all `SUCCESS` statuses
are accepted. No retries: a timeout/disconnect may mean the server accepted a
message but the result was lost. A logged sample is not evidence of acceptance;
server acceptance is not evidence of human receipt.

## Live E-Trade quote (desktop spike)

```sh
devenv --option enterShell:string "" shell -- cargo run --locked -- --etrade
```

`--etrade` fetches one production AVGO equity quote and prints the sale estimate
using the same share settings and mock cost basis as local polling. Only the
price is live. It does not poll, write `prices.log`, send Signal messages, or
place orders. It cannot be combined with `--debug` or `--send-signal`.

On first use, enter your production API key and secret at the hidden prompts.
Credential priority is **saved OS keychain → paired `ETRADE_API_KEY` and
`ETRADE_API_SECRET` environment variables → hidden prompts**. Partial, empty
or invalid environment credentials fail safely. Keep credentials out of shell
history, project files and logs. Open the displayed official authorization URL,
approve access in your browser, then enter the verifier at the hidden prompt.
Do not share the authorization URL. This is OAuth 1.0 with an out-of-band
verifier, not OAuth2 device-code polling.

The prototype stores credentials and access tokens in the OS keychain. On
Linux this requires a running desktop Secret Service and an unlocked login
collection. Unavailable or corrupt storage fails without a plaintext fallback.
To change credentials or reset a corrupt session, remove the `move-maker` /
`production-etrade-session` keychain entry (Linux label: `secret for etradectl
production-etrade-session@move-maker`).

A usable saved token avoids further prompts. Tokens expire at [midnight US
Eastern](https://apisb.etrade.com/docs/api/authorization/get_access_token.html)
on their authorization date (accounting for daylight saving), or after two
idle hours. Successful requests update last use without extending midnight
expiry. After expiry, inactivity or a backward clock change, browser approval
is required again, but the saved API credentials are retained.

The account needs realtime market-data entitlement. Only `REALTIME` AVGO equity
responses with a valid last-trade price are used; delayed, extended-hours,
missing or invalid data fail without an estimate or mock fallback. The displayed
UTC time is the quote timestamp, not necessarily the last trade time. Errors
are redacted, including unexpected panics in the E-Trade transport.

The user verified live authentication and quote retrieval during the spike.
Live cross-run token reuse, environment bootstrap and OS keychain behavior
still need separate verification. Offline tests use an in-memory store and
synthetic quotes. The [spike ticket](.tickets/implement-api-for-etrade.md)
records the follow-up server design: a dedicated secret manager with a
least-privilege workload identity and an operator session handoff. It is not
implemented, and a secret manager does not remove browser approval or token
expiry.

## Verification

```sh
devenv --option enterShell:string "" shell -- cargo fmt --check
devenv --option enterShell:string "" shell -- cargo test --locked --offline
devenv --option enterShell:string "" shell -- cargo build --locked --offline
```

Tests use only OS-assigned loopback fake TCP servers and dummy accounts,
including credential/RPC/recipient errors, timeouts, safe defaults, formatting
and eligible samples. The real one-second polling interval regression remains.
**No production sends, account operations or daemon restarts were performed.
Manual recipient confirmation is still unperformed.**
