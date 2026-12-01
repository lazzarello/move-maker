use signal_cli_jsonrpc_client::{RpcClient, connect_tcp};
use std::{fs, future::Future, io, path::Path, time::Duration};
use tokio::runtime::Runtime;

#[derive(Debug, Default, PartialEq)]
pub struct Options {
    pub send_signal: bool,
    pub debug: bool,
    pub etrade: bool,
    pub etrade_debug: bool,
    pub help: bool,
}

impl Options {
    pub fn poll_interval(&self) -> Duration {
        if self.debug {
            Duration::from_secs(10)
        } else {
            crate::POLL_INTERVAL
        }
    }
}

pub fn parse_args(args: impl IntoIterator<Item = String>) -> io::Result<Options> {
    let mut option = Options::default();
    for arg in args {
        match arg.as_str() {
            "--send-signal" if !option.send_signal => option.send_signal = true,
            "--debug" if !option.debug => option.debug = true,
            "--etrade" if !option.etrade => option.etrade = true,
            "--etrade-debug" if !option.etrade_debug => option.etrade_debug = true,
            "-h" | "--help" => option.help = true,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Unknown or repeated argument: {arg}; use --help"),
                ));
            }
        }
    }
    if !option.help
        && (option.etrade || option.etrade_debug)
        && (option.debug || (option.etrade && option.etrade_debug))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose only one polling mode: --debug, --etrade, or --etrade-debug",
        ));
    }
    Ok(option)
}

pub struct Config {
    pub shares: i32,
    pub phones: Option<(String, String)>,
}

impl Config {
    pub fn load(path: &Path, send_signal: bool) -> io::Result<Self> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound && !send_signal => {
                println!("[settings] No settings.json; using 100 mock shares.");
                return Ok(Self {
                    shares: 100,
                    phones: None,
                });
            }
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!(
                        "Cannot read {}: {error}. Copy settings.example.json to settings.json and set shares and both phone numbers.",
                        path.display()
                    ),
                ));
            }
        };
        Self::parse(&text, send_signal).map_err(|reason| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: {reason}", path.display()),
            )
        })
    }

    fn parse(text: &str, send_signal: bool) -> Result<Self, String> {
        let config: serde_json::Value = serde_json::from_str(text).map_err(|error| {
            format!(
                "Invalid JSON at line {}, column {}",
                error.line(),
                error.column()
            )
        })?;
        let shares = config["shares"]
            .as_u64()
            .and_then(|shares| i32::try_from(shares).ok())
            .ok_or("shares must be a nonnegative whole number no larger than 2147483647")?;
        if !send_signal {
            return Ok(Self {
                shares,
                phones: None,
            });
        }
        let phone = |key| {
            config.get(key).and_then(serde_json::Value::as_str).filter(|number| {
                number.strip_prefix('+').is_some_and(|digits| {
                    (2..=15).contains(&digits.len()) && !digits.starts_with('0')
                        && digits.bytes().all(|digit| digit.is_ascii_digit())
                })
            }).map(str::to_owned).ok_or_else(|| format!("{key} must be an international phone number starting with + and a country code"))
        };
        Ok(Self {
            shares,
            phones: Some((phone("sender")?, phone("recipient")?)),
        })
    }
}

pub fn message(value: i128, basis: i128, tax: i128, live_price: Option<i64>) -> String {
    let (prefix, note) = match live_price {
        Some(price) => (
            format!(
                "AVGO live price: {}; ",
                super::format_cents(i128::from(price))
            ),
            " (mock cost basis)",
        ),
        None => ("[DEBUG] AVGO ".to_owned(), ""),
    };
    format!(
        "{prefix}profit: {}, sale: {}, tax: {}{note}",
        super::format_cents(value - basis - tax),
        super::format_cents(value),
        super::format_cents(tax)
    )
}

pub fn delivery(phones: Option<(String, String)>) -> io::Result<impl Fn(String) -> io::Result<()>> {
    let signal = if let Some((sender, recipient)) = phones {
        let client = connect("127.0.0.1:7583", &sender, Duration::from_secs(5))
            .inspect_err(|error| println!("[signal] ERROR: {error}"))?;
        Some((client, recipient))
    } else {
        println!("[signal] Disabled: use --send-signal to enable sending.");
        None
    };
    Ok(move |message| match &signal {
        Some((signal, recipient)) => signal
            .send(recipient, message)
            .inspect_err(|error| println!("[signal] ERROR: {error}")),
        None => Ok(()),
    })
}

pub struct Signal<C> {
    runtime: Runtime,
    client: C,
    sender: String,
    wait: Duration,
}

const LINK_GUIDANCE: &str = "If this device is missing/unlinked or credentials were rejected, run `signal-cli link` and scan its QR/link using Signal on your phone: Settings > Linked Devices > Link New Device; then restart the daemon when ready. No automatic linking is performed.";

fn rpc_error(context: &str, error: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("Signal {context} failed: {error}. {LINK_GUIDANCE}"))
}

fn bounded<T>(runtime: &Runtime, wait: Duration, future: impl Future<Output = T>) -> io::Result<T> {
    runtime.block_on(async {
        tokio::time::timeout(wait, future).await.map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "Signal request timed out; outcome may be unknown. No retry was made.",
            )
        })
    })
}

pub fn connect<'a>(
    endpoint: &'a str,
    sender: &str,
    wait: Duration,
) -> io::Result<Signal<impl RpcClient + use<'a>>> {
    println!("[signal] Connecting to TCP JSON-RPC at {endpoint} for sender {sender}.");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let client = bounded(&runtime, wait, connect_tcp(endpoint))?.map_err(|error| {
        io::Error::new(error.kind(), format!("Cannot connect to Signal TCP JSON-RPC at {endpoint}: {error}. When ready, restart the daemon to activate --tcp 127.0.0.1:7583; HTTP port 8080 is not a TCP JSON-RPC endpoint."))
    })?;
    println!("[signal] Connected; validating sender with listDevices.");
    // listAccounts is multi-account-only. listDevices checks credentials upstream
    // on single-account daemons too; their -a setting determines the account.
    let devices = bounded(&runtime, wait, client.list_devices(Some(sender.into())))?
        .map_err(|error| rpc_error("sender validation (listDevices)", error))?;
    let valid = devices.as_array().is_some_and(|devices| {
        !devices.is_empty()
            && devices.iter().all(|device| {
                device["id"].as_u64().is_some_and(|id| id > 0)
                    && (device["name"].is_null() || device["name"].is_string())
                    && device["createdTimestamp"].as_u64().is_some()
                    && device["lastSeenTimestamp"].as_u64().is_some()
            })
    });
    if !valid {
        return Err(io::Error::other(format!(
            "Signal sender validation returned an empty or unexpected device list: {devices}. {LINK_GUIDANCE}"
        )));
    }
    println!(
        "[signal] Sender validation succeeded ({} linked devices).",
        devices.as_array().unwrap().len()
    );
    Ok(Signal {
        runtime,
        client,
        sender: sender.into(),
        wait,
    })
}

impl<C: RpcClient> Signal<C> {
    pub fn send(&self, recipient: &str, message: String) -> io::Result<()> {
        println!("[signal] Sending to {recipient}: {message}");
        // Use the RPC directly: SignalMessage::send discards per-recipient results.
        let result = bounded(
            &self.runtime,
            self.wait,
            self.client.send(
                Some(self.sender.clone()),
                vec![recipient.into()],
                vec![],
                false,
                false,
                message,
                vec![],
                false,
                vec![],
                vec![],
                None,
                None,
                None,
                vec![],
                vec![],
                vec![],
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
        )?
        .map_err(|error| rpc_error("send (not retried)", error))?;
        let valid = result["timestamp"].as_u64().is_some_and(|time| time > 0)
            && result["results"].as_array().is_some_and(|results| {
                !results.is_empty()
                    && results.iter().all(|result| {
                        result["type"] == "SUCCESS"
                            && result["recipientAddress"]["number"] == recipient
                            && result.get("groupId").is_none_or(serde_json::Value::is_null)
                    })
            });
        if !valid {
            return Err(io::Error::other(format!(
                "Signal send failed or returned an unexpected recipient result (not retried): {result}"
            )));
        }
        println!(
            "[signal] Server accepted message for {recipient}; timestamp={}. This is not a delivery/read receipt.",
            result["timestamp"]
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
        time::Instant,
    };

    const SENDER: &str = "+12025550100";
    const RECIPIENT: &str = "+12025550101";
    const WAIT: Duration = Duration::from_secs(2);

    enum Reply {
        Json(Value),
        Close,
        Stall,
    }

    // Every test listener uses an OS-assigned loopback port and dummy accounts.
    fn fake(replies: Vec<Reply>) -> (String, thread::JoinHandle<Vec<Value>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = listener.local_addr().unwrap().to_string();
        listener.set_nonblocking(true).unwrap();
        let handle = thread::spawn(move || {
            let start = Instant::now();
            let stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        assert!(start.elapsed() < WAIT, "client never connected");
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err(error) => panic!("{error}"),
                }
            };
            stream.set_read_timeout(Some(WAIT)).unwrap();
            stream.set_write_timeout(Some(WAIT)).unwrap();
            let mut reader = BufReader::new(stream);
            let mut requests = Vec::new();
            for reply in replies {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                let request: Value = serde_json::from_str(&line).unwrap();
                let mut response = json!({"jsonrpc":"2.0", "id":request["id"]});
                requests.push(request);
                match reply {
                    Reply::Json(fields) => response
                        .as_object_mut()
                        .unwrap()
                        .extend(fields.as_object().unwrap().clone()),
                    Reply::Close => return requests,
                    Reply::Stall => {
                        thread::sleep(Duration::from_millis(150));
                        return requests;
                    }
                }
                writeln!(reader.get_mut(), "{response}").unwrap();
            }
            let mut extra = String::new();
            assert_eq!(
                reader.read_line(&mut extra).unwrap(),
                0,
                "unexpected extra RPC: {extra}"
            );
            requests
        });
        (endpoint, handle)
    }

    fn devices() -> Reply {
        Reply::Json(
            json!({"result":[{"id":1,"name":null,"createdTimestamp":123,"lastSeenTimestamp":456}]}),
        )
    }

    fn accepted() -> Reply {
        Reply::Json(json!({"result":{"timestamp":123,"results":[{
            "recipientAddress":{"uuid":"dummy-uuid","number":RECIPIENT,"username":null},
            "type":"SUCCESS"
        }]}}))
    }

    #[test]
    fn flags_are_explicit_and_help_never_sends() {
        for (args, send_signal, debug, help) in [
            (vec![], false, false, false),
            (vec!["--send-signal"], true, false, false),
            (vec!["--debug"], false, true, false),
            (vec!["--debug", "--send-signal"], true, true, false),
            (vec!["--send-signal", "--debug"], true, true, false),
            (vec!["--help"], false, false, true),
            (vec!["-h"], false, false, true),
            (vec!["--send-signal", "--help"], true, false, true),
            (vec!["--help", "--send-signal"], true, false, true),
            (vec!["--debug", "--send-signal", "--help"], true, true, true),
        ] {
            let options = parse_args(args.into_iter().map(str::to_owned)).unwrap();
            assert_eq!(
                options,
                Options {
                    send_signal,
                    debug,
                    help,
                    ..Options::default()
                }
            );
            assert_eq!(
                options.poll_interval(),
                Duration::from_secs(if debug { 10 } else { 5400 })
            );
        }
        for args in [
            vec!["--send"],
            vec!["oops"],
            vec!["--send-signal", "--bad"],
            vec!["--help", "--bad"],
            vec!["--send-signal", "--send-signal"],
            vec!["--debug", "--debug"],
            vec!["--debug", "--bad"],
        ] {
            assert!(parse_args(args.into_iter().map(str::to_owned)).is_err());
        }
    }

    #[test]
    fn etrade_modes_allow_signal_but_not_other_polling_modes() {
        let parse = |args: &[&str]| parse_args(args.iter().map(|arg| (*arg).to_owned()));
        for mode in ["--etrade", "--etrade-debug"] {
            assert_eq!(
                parse(&[mode]).unwrap(),
                Options {
                    etrade: mode == "--etrade",
                    etrade_debug: mode == "--etrade-debug",
                    ..Options::default()
                }
            );
            assert!(parse(&[mode, "--help"]).unwrap().help);
            assert!(parse(&[mode, "--send-signal"]).unwrap().send_signal);
            assert!(parse(&["--send-signal", mode]).unwrap().send_signal);
            for flag in ["--debug", "--etrade", "--etrade-debug"] {
                assert!(parse(&[flag, mode]).is_err());
            }
        }
    }

    #[test]
    fn settings_require_shares_and_only_require_phones_for_signal() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("settings.example.json");
        let config = Config::load(&path, true).unwrap();
        assert_eq!(config.shares, 100);
        assert_eq!(config.phones.unwrap(), (SENDER.into(), RECIPIENT.into()));

        let local = Config::parse(r#"{"shares":12}"#, false).unwrap();
        assert_eq!(local.shares, 12);
        assert!(local.phones.is_none());
        for (text, field) in [
            ("{", "Invalid JSON"),
            ("{}", "shares"),
            (r#"{"shares":-1}"#, "shares"),
            (r#"{"shares":1.5}"#, "shares"),
            (r#"{"shares":2147483648}"#, "shares"),
            (r#"{"shares":100,"sender":123}"#, "sender"),
            (r#"{"shares":100,"sender":"+02025550100"}"#, "sender"),
            (r#"{"shares":100,"sender":"+12025550100"}"#, "recipient"),
            (
                r#"{"shares":100,"sender":"+12025550100","recipient":"+1 2025550101"}"#,
                "recipient",
            ),
            (
                r#"{"shares":100,"sender":"+12025550100","recipient":"+1234567890123456"}"#,
                "recipient",
            ),
        ] {
            assert!(Config::parse(text, true).err().unwrap().contains(field));
        }
    }

    #[test]
    fn messages_include_after_basis_after_tax_profit_and_signed_dollars() {
        assert_eq!(
            message(200, 0, 100, None),
            "[DEBUG] AVGO profit: $1.00, sale: $2.00, tax: $1.00"
        );
        assert_eq!(
            message(1500, 500, 150, None),
            "[DEBUG] AVGO profit: $8.50, sale: $15.00, tax: $1.50"
        );
        assert_eq!(
            message(100, 101, 0, None),
            "[DEBUG] AVGO profit: -$0.01, sale: $1.00, tax: $0.00"
        );
        assert_eq!(
            message(0, 0, 0, None),
            "[DEBUG] AVGO profit: $0.00, sale: $0.00, tax: $0.00"
        );
    }

    #[test]
    fn fake_auth_and_sends_match_only_eligible_recorded_samples() {
        let (endpoint, server) = fake(vec![
            devices(),
            accepted(),
            accepted(),
            accepted(),
            accepted(),
            accepted(),
        ]);
        let config = Config::parse(include_str!("../settings.example.json"), true).unwrap();
        let max_shares = config.shares / 2;
        let basis = i64::from(max_shares) * 14_248;
        let (sender, recipient) = config.phones.unwrap();
        let signal = connect(&endpoint, &sender, WAIT).unwrap();
        let send = |value, basis, tax| signal.send(&recipient, message(value, basis, tax, None));
        let path = std::env::temp_dir().join(format!(
            "move-maker-signal-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        let mut regular_times = [
            "2026-06-01T15:00:00Z",
            "2026-06-01T16:30:00Z",
            "2026-06-01T18:00:00Z",
        ]
        .into_iter();
        crate::poll_prices(
            &path,
            "AVGO",
            max_shares,
            &[basis],
            Duration::ZERO,
            || regular_times.next().unwrap().parse().unwrap(),
            send,
        )
        .unwrap();
        let mut times = [
            "2026-06-01T15:00:00Z",
            "2026-06-01T23:59:59Z",
            "2026-06-02T00:00:00Z",
        ]
        .into_iter();
        crate::poll_prices(
            &path,
            "AVGO",
            max_shares,
            &[basis],
            Duration::ZERO,
            || times.next().unwrap().parse().unwrap(),
            send,
        )
        .unwrap();
        // Entirely out-of-window runs must send nothing, either.
        crate::poll_prices(
            &path,
            "AVGO",
            max_shares,
            &[],
            Duration::ZERO,
            || "2026-06-02T00:00:00Z".parse().unwrap(),
            send,
        )
        .unwrap();
        drop(signal);
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 6);
        assert_eq!(requests[0]["method"], "listDevices");
        assert_eq!(requests[0]["params"], json!({"account":SENDER}));
        let log = std::fs::read_to_string(&path).unwrap();
        assert_eq!(log.lines().count(), 5);
        for (line, request) in log.lines().zip(&requests[1..]) {
            let price: i64 = line
                .split("price_usd_cents=")
                .nth(1)
                .unwrap()
                .split(",")
                .next()
                .unwrap()
                .parse()
                .unwrap();
            let (value, tax) = crate::sale_value_and_tax_cents(max_shares, price, &[basis]);
            assert!(line.ends_with(&format!("tax_usd_cents={tax})")));
            assert_eq!(request["method"], "send");
            assert_eq!(request["params"]["account"], SENDER);
            assert_eq!(request["params"]["recipients"], json!([RECIPIENT]));
            assert_eq!(
                request["params"]["message"],
                message(value, i128::from(basis), tax, None)
            );
            assert_eq!(request["params"]["attachments"], json!([]));
            assert_eq!(request["params"]["groupIds"], json!([]));
            assert_eq!(request["params"]["noteToSelf"], false);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn live_poll_runtime_can_send_over_signal() {
        let (endpoint, server) = fake(vec![devices(), accepted()]);
        let signal = connect(&endpoint, SENDER, WAIT).unwrap();
        let message = message(69_136, 28_496, 6_096, Some(34_568));
        Runtime::new().unwrap().block_on(async {
            tokio::task::block_in_place(|| signal.send(RECIPIENT, message.clone())).unwrap();
        });
        drop(signal);
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1]["method"], "send");
        assert_eq!(requests[1]["params"]["recipients"], json!([RECIPIENT]));
        assert_eq!(requests[1]["params"]["message"], message);
    }

    #[test]
    fn sender_validation_errors_keep_details_and_give_conditional_link_guidance() {
        for reply in [
            json!({"error":{"code":-32602,"message":"Specified account does not exist"}}),
            json!({"error":{"code":-3,"message":"Failed to get linked devices: Authorization failed!"}}),
            json!({"error":{"code":-3,"message":"Failed to get linked devices: network unavailable"}}),
            json!({"result":[]}),
            json!({"result":{"unexpected":true}}),
        ] {
            let (endpoint, server) = fake(vec![Reply::Json(reply.clone())]);
            let error = connect(&endpoint, SENDER, WAIT).err().unwrap().to_string();
            assert!(error.contains("signal-cli link"), "{error}");
            assert!(error.contains("Linked Devices"), "{error}");
            if let Some(message) = reply["error"]["message"].as_str() {
                assert!(error.contains(message), "{error}");
            }
            assert!(!error.contains("not authenticated"));
            assert_eq!(server.join().unwrap().len(), 1);
        }
    }

    #[test]
    fn send_rpc_recipient_malformed_and_transport_failures_are_not_success_or_retried() {
        for reply in [
            Reply::Json(
                json!({"error":{"code":-4,"message":"Failed to send message due to untrusted identities", "data":{"response":{"timestamp":123,"results":[{"type":"IDENTITY_FAILURE"}]}}}}),
            ),
            Reply::Json(
                json!({"result":{"timestamp":123,"results":[{"recipientAddress":{"number":RECIPIENT},"type":"NETWORK_FAILURE"}]}}),
            ),
            Reply::Json(
                json!({"result":{"timestamp":123,"results":[{"recipientAddress":{"number":"+12025550102"},"type":"SUCCESS"}]}}),
            ),
            Reply::Json(json!({"result":{"timestamp":123,"results":[]}})),
            Reply::Json(json!({"result":{"timestamp":123}})),
            Reply::Json(json!({"result":null})),
            Reply::Close,
            Reply::Stall,
        ] {
            let (endpoint, server) = fake(vec![devices(), reply]);
            let mut signal = connect(&endpoint, SENDER, WAIT).unwrap();
            signal.wait = Duration::from_millis(50);
            let error = signal.send(RECIPIENT, message(0, 0, 0, None)).unwrap_err();
            assert!(!error.to_string().is_empty());
            drop(signal);
            assert_eq!(server.join().unwrap().len(), 2);
        }
    }

    #[test]
    fn connection_failure_is_actionable_and_unresponsive_validation_is_bounded() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = listener.local_addr().unwrap().to_string();
        drop(listener);
        let error = connect(&endpoint, SENDER, WAIT).err().unwrap().to_string();
        assert!(error.contains("restart"), "{error}");
        assert!(error.contains("8080"), "{error}");
        assert!(!error.contains("unlinked"), "{error}");
        let (endpoint, server) = fake(vec![Reply::Stall]);
        let start = Instant::now();
        let error = connect(&endpoint, SENDER, Duration::from_millis(50))
            .err()
            .unwrap();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < WAIT);
        assert_eq!(server.join().unwrap().len(), 1);
    }
}
