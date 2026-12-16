{
  description = "SyncMark: smart bookmark firmware core and BookOrbit companion";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          # Rust comes from rustup, pinned by rust-toolchain.toml: cargokit (used by
          # flutter_rust_bridge) installs the iOS/Android targets through rustup.
          packages = with pkgs; [
            rustup
            flutter_rust_bridge_codegen
            pkg-config
            curl
            # Flashing the nRF52840 DK (`cargo run --release` in firmware/).
            probe-rs-tools
          ]
          # On macOS use Xcode plus the Flutter SDK matching `app/.flutter-version`; nixpkgs'
          # Flutter cannot drive Xcode builds.
          ++ lib.optionals stdenv.hostPlatform.isLinux [ flutter ];

          # nrf-sdc-sys / nrf-mpsl-sys (firmware BLE) generate their bindings with bindgen.
          LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";

          shellHook = ''
            export RUSTUP_HOME="''${RUSTUP_HOME:-$HOME/.rustup}"
            export PATH="''${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"

            # testcontainers talks to the Docker API; on a podman host point it at the user socket.
            if [ -z "''${DOCKER_HOST:-}" ] && [ -S "''${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/podman/podman.sock" ]; then
              export DOCKER_HOST="unix://''${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/podman/podman.sock"
              export TESTCONTAINERS_RYUK_DISABLED=true
            fi
          '';
        };

        # End-to-end tests against a containerised BookOrbit (see e2e/README.md):
        # `nix develop .#e2e`.
        e2e = pkgs.mkShell {
          packages = with pkgs; [
            curl
            zip
            (python3.withPackages (p: [ p.playwright ]))
          ];
          PLAYWRIGHT_BROWSERS_PATH = "${pkgs.playwright-driver.browsers}";
          PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS = "true";
        };
      });

      formatter = forAll (pkgs: pkgs.nixfmt-rfc-style);
    };
}
