{ pkgs, lib, config, inputs, ... }:

let
  signalPkgs = import inputs.nixpkgs-signal {
    system = pkgs.stdenv.hostPlatform.system;
  };
  readSignalSender = ''${pkgs.jq}/bin/jq -ers 'select(length == 1) | .[0].sender | strings | select(test("\\A\\+[1-9][0-9]{1,14}\\z"))' "$DEVENV_ROOT/settings.json"'';
in
{
  packages = [ pkgs.git pkgs.pkg-config pkgs.openssl signalPkgs.signal-cli ];
  languages.rust.enable = true;

  processes.signal-cli.exec = ''
    if ! sender=$(${readSignalSender}); then
      echo 'Set sender to your linked Signal phone number in settings.json (see README.md).' >&2
      exit 1
    fi
    exec ${signalPkgs.signal-cli}/bin/signal-cli -a "$sender" daemon \
      --http 127.0.0.1:8080 --tcp 127.0.0.1:7583
  '';

  enterShell = ''
    if ${readSignalSender} >/dev/null 2>&1 && ! devenv processes status signal-cli >/dev/null 2>&1; then
      devenv up -d signal-cli
    fi
  '';
}
