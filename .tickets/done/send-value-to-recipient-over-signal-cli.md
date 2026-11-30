# Send value to recipient

## Goals

Use the `signal-cli` in JSON-RPC mode to send the values (profit, sale_value, tax) to the recipient's phone number. The result should be equivalent to the command line below.

```sh
signal-cli -a +12025550100 \
  send \
  -m '[DEBUG] AVGO profit: $1.00, sale: $2.00, tax: $1.00' \
  +12025550101
```

The example uses placeholder phone numbers. The app reads `sender` and `recipient` from the Git-ignored `settings.json`; the daemon reads `sender` from the same file. The client uses TCP JSON-RPC on `127.0.0.1:7583` to send each eligible mock sample.

## Acceptance

The signal-cli is assumed to be authenticated on the system where this program runs. If it is not, exit with an error describing how to authenticate. If it is authenticated, the message must be send over the JSON-RPC socket and return success. The recipient must manually confirm receipt of the message.

## Implementation / manual acceptance

Implemented explicit `--send-signal` opt-in; default polling never contacts Signal.
See `README.md` for safe development commands, TCP transport, manual daemon
restart/linking instructions and response-validation limits. HTTP 127.0.0.1:8080
is preserved alongside the new loopback TCP listener 127.0.0.1:7583.

Automated checks use isolated fake TCP JSON-RPC servers and dummy accounts only.
The existing daemon/account was not changed at runtime. Real sending and manual
recipient confirmation remain deliberately unperformed; acceptance is not yet
verified end-to-end.
