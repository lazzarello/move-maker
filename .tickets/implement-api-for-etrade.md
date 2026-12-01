# Spike: authenticate with E-Trade and retrieve an AVGO quote

## Goal

Prove that the application can authenticate with a production E-Trade account and retrieve a realtime AVGO price using the `etrade` crate. Establish the authentication and session-storage approach for later headless/server deployment; this spike does not deliver that deployment.

E-Trade uses OAuth 1.0 browser authorization and an out-of-band verifier code, not OAuth2 device-code polling.

## Acceptance

### Interactive authentication and quote retrieval

- Keep hidden interactive entry of the production API key and secret. The user can open the official authorization URL, approve access in a browser, and enter the verifier code interactively.
- Retrieve an authenticated realtime AVGO equity quote and use its real price in the existing printed price, sale-value, profit and tax output instead of the mock price.
- Fail safely on authentication, network, invalid-response or unavailable realtime-data errors. Do not substitute a mock or zero price, or expose secrets in errors or logs.

### Session and credential prototype

- Demonstrate securely saving and reusing the API credentials and OAuth access token/secret across runs. The existing OS keychain implementation is a desktop prototype, not the headless/server storage target.
- For the prototype, credential priority remains saved credentials, then the paired environment variables `ETRADE_API_KEY` and `ETRADE_API_SECRET`, then hidden interactive prompts. Reject partial, empty or invalid environment credentials without displaying their values.
- Environment variables are an optional credential-delivery mechanism, not a durable secret store. Do not put secrets in project files, `devenv.nix`, the Nix store or logs.
- Reuse a usable cached token without credential or verifier prompts. Access tokens expire at midnight US Eastern on their authorization date, accounting for daylight-saving time; this is not a fixed 24-hour lifetime.
- Tokens also become inactive after two hours without requests. The prototype may require browser reauthorization after inactivity or expiry, while retaining API credentials so they need not be entered again. Automatic inactive-token renewal is not required for this spike.
- Update last-use time after a successful request without extending the midnight expiry. Do not reuse expired, inactive or clock-rollback-invalidated tokens.
- Missing sessions follow first-run authorization. Corrupt sessions or unavailable secure storage fail with an actionable, redacted error; never silently fall back to plaintext storage.
- Cover persistence, credential precedence, expiry/DST boundaries, inactivity and invalid cache/input handling with offline tests.

### Agreed headless/server target

- Use a **dedicated secret manager** as the durable store for production API credentials and reusable OAuth token/secret material. A desktop Secret Service keychain or plaintext disk cache is not the server target.
- The deployed application should access only its own secrets using a least-privilege workload identity, rather than a new long-lived secret embedded in application configuration. The selected service must support access auditing, credential rotation and revocation.
- Keep hidden interactive API key/secret entry as a supported operator/bootstrap path. Optional environment delivery remains secondary and does not replace the secret manager.
- Document the operator authorization/session-handoff requirement: a secret manager does not remove E-Trade's browser approval or midnight token expiry. Do not claim indefinite unattended operation or automate account login/MFA.
- Record this decision and the prototype's limitations. Select and integrate a secret-manager provider, deployment identity and secure operator-to-server session handoff in a follow-up implementation ticket, not this spike.

## Verification evidence

- The user has verified live interactive authentication and the AVGO quote against E-Trade.
- Offline session/environment tests pass. Live cross-run session reuse, environment credential bootstrap and OS keychain behavior still require separate verification.
- Spike findings must distinguish demonstrated behavior from the agreed but unimplemented headless/server architecture. Passing the spike is not production-readiness approval.

Token lifetime reference: https://apisb.etrade.com/docs/api/authorization/get_access_token.html

## Non-Goals

- Supporting securities other than AVGO.
- Selecting, provisioning or integrating a production secret-manager provider in this spike.
- Server deployment, perpetual unattended authentication, automated browser login/MFA, polling, messaging or order placement.
