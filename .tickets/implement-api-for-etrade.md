# Get the value of a security at a time

## Goal

Use real data from the realtime API from a valid E-Trade account to get the current price of a security. This feature depends on a mock API existing for testing code that depends on an external data source for values of a security.

## Acceptance

A price for the security AVGO is returned from the E-Trade platform through an authenticated user and API request.

## Non-Goals

Make this feature apply to any security. We only care about AVGO right now.
