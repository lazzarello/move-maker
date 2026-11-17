# Mock price API for e-trade

## Goal

Create an API to test our program without an external dependency on the E-Trade platform. The API should return a random price from $300 to $400 USD for the security AVGO.

## Acceptance

Queries to this API with a symbol and a timestamp will return a timestamp and a price in USD for only the security AVGO. The API can take any symbol but we only pass AVGO and assume it always exists. Do not implement a "symbol not found" error path. That depends on a real external API so we don't assume the interface.
