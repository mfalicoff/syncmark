{
  description = "SyncMark: smart bookmark firmware core and BookOrbit companion";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      devShells = nixpkgs.lib.recursiveUpdate (forAll (pkgs: {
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
      }))
      {
        # Android SDK + NDK + emulator for building and testing the app on Linux:
        # `nix develop .#android` (unfree; the SDK licences are accepted here). See app/README.md.
        x86_64-linux.android =
          let
            pkgs = import nixpkgs {
              system = "x86_64-linux";
              config = {
                allowUnfree = true;
                android_sdk.accept_license = true;
              };
            };
            # Must match the app: compileSdk 36, Flutter's ndkVersion, and what AGP / plugins ask for.
            android = pkgs.androidenv.composeAndroidPackages {
              platformVersions = [ "34" "35" "36" ];
              buildToolsVersions = [ "35.0.0" "36.0.0" ];
              includeNDK = true;
              ndkVersions = [ "28.2.13676358" ];
              includeCmake = false;
              includeEmulator = true;
              includeSystemImages = true;
              systemImageTypes = [ "google_apis" ];
              abiVersions = [ "x86_64" ];
            };
            sdk = "${android.androidsdk}/libexec/android-sdk";
          in
          pkgs.mkShell {
            inputsFrom = [ self.devShells.x86_64-linux.default ];
            packages = [ android.androidsdk pkgs.jdk17 ];
            ANDROID_HOME = sdk;
            ANDROID_SDK_ROOT = sdk;
            ANDROID_NDK_HOME = "${sdk}/ndk/28.2.13676358";
            JAVA_HOME = pkgs.jdk17.home;
            # AGP fetches aapt2 from Maven as a generic Linux binary, which NixOS cannot run.
            GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${sdk}/build-tools/36.0.0/aapt2";
            shellHook = self.devShells.x86_64-linux.default.shellHook + ''
              export ANDROID_USER_HOME="''${ANDROID_USER_HOME:-$HOME/.android}"
              export ANDROID_AVD_HOME="$ANDROID_USER_HOME/avd"
            '';
          };
      };

      formatter = forAll (pkgs: pkgs.nixfmt-rfc-style);
    };
}
