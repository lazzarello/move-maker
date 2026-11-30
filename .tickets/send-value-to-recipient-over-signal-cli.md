# Send value to recipient

## Goals

Use the `signal-cli` in JSON-RPC mode to send the values ("AVGO", sale_value, tax) to the recipient's phone number.

## Acceptance

The signal-cli is assumed to be authenticated on the system where this program runs. If it is not, exit with an error describing how to authenticate. If it is authenticated, the message must be send over the JSON-RPC socket and return success. The recipient must manually confirm receipt of the message.
